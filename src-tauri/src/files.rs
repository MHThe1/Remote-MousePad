//! Files between the phone and the PC. The phone asks over its paired WebSocket and gets a ticket:
//! a random address, good for one file and an hour, to send the file to or fetch it from
//! over HTTP. Without a ticket nothing can be read or written, and the only files that can be
//! fetched are those the user copied on the PC.

use crate::pairing::discovery_origin;
use axum::body::Body;
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderMap, Response, StatusCode};
use axum::routing::{get, MethodRouter};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const ROUTE: &str = "/api/files/{ticket}";
/// All files of one transfer get theirs at the start, so this must outlast sending large videos.
const TICKET_LIFETIME: Duration = Duration::from_secs(60 * 60);
/// Most files in one go.
pub const MAX_FILES: usize = 200;
const CHUNK_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq)]
enum Ticket {
    /// The phone may send a file with this name.
    Upload(String),
    /// It did, and here it is.
    Uploaded(PathBuf),
    /// The phone may fetch this file.
    Download(PathBuf),
}

pub struct Files {
    /// Where files from phones are saved.
    folder: PathBuf,
    tickets: Mutex<HashMap<String, (Ticket, Instant)>>,
}

/// A file the phone can fetch.
#[derive(serde::Serialize)]
pub struct Offered {
    ticket: String,
    name: String,
    size: u64,
}

impl Files {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, tickets: Mutex::default() }
    }

    /// Saves to the user's Downloads folder.
    pub fn in_downloads() -> Self {
        Self::new(dirs::download_dir().unwrap_or_else(std::env::temp_dir))
    }

    fn issue(&self, ticket: Ticket) -> String {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).expect("OS random number generator unavailable");
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut tickets = self.tickets.lock().unwrap();
        tickets.retain(|_, (_, issued)| issued.elapsed() < TICKET_LIFETIME);
        tickets.insert(id.clone(), (ticket, Instant::now()));
        id
    }

    fn look_up(&self, id: &str) -> Option<Ticket> {
        let tickets = self.tickets.lock().unwrap();
        let (ticket, issued) = tickets.get(id)?;
        (issued.elapsed() < TICKET_LIFETIME).then(|| ticket.clone())
    }

    /// Tickets for the phone to send files with these names, in the same order.
    pub fn expect_uploads(&self, names: &[String]) -> Vec<String> {
        names.iter().take(MAX_FILES).map(|n| self.issue(Ticket::Upload(safe_name(n)))).collect()
    }

    /// The files saved with these tickets, which are then used up.
    pub fn take_uploaded(&self, ids: &[String]) -> Vec<PathBuf> {
        let mut tickets = self.tickets.lock().unwrap();
        ids.iter()
            .filter_map(|id| match tickets.get(id)?.0.clone() {
                Ticket::Uploaded(path) => tickets.remove(id).map(|_| path),
                _ => None,
            })
            .collect()
    }

    /// Offer these files to the phone. Folders and missing files are left out.
    pub fn offer(&self, paths: &[PathBuf]) -> Vec<Offered> {
        paths
            .iter()
            .filter_map(|path| {
                let info = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
                let name = path.file_name()?.to_string_lossy().into_owned();
                Some((path, name, info.len()))
            })
            .take(MAX_FILES)
            .map(|(path, name, size)| {
                Offered { ticket: self.issue(Ticket::Download(path.clone())), name, size }
            })
            .collect()
    }

    /// Save what the phone sends. Never overwrites a file, and leaves nothing behind on failure.
    async fn receive(&self, id: &str, body: Body) -> Result<PathBuf, StatusCode> {
        let name = {
            // Taken out, so that a ticket can't be used twice at the same time.
            let mut tickets = self.tickets.lock().unwrap();
            match tickets.get(id) {
                Some((Ticket::Upload(_), issued)) if issued.elapsed() < TICKET_LIFETIME => {}
                _ => return Err(StatusCode::NOT_FOUND),
            }
            match tickets.remove(id) {
                Some((Ticket::Upload(name), _)) => name,
                _ => return Err(StatusCode::NOT_FOUND),
            }
        };
        let (path, file) = create_new(&self.folder, &name).map_err(|e| {
            eprintln!("[Files] Can't save {name} in {}: {e}", self.folder.display());
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        let unfinished = RemoveUnlessKept(Some(path.clone()));
        if let Err(e) = write_all(tokio::fs::File::from_std(file), body).await {
            eprintln!("[Files] {name} did not arrive completely: {e}");
            return Err(StatusCode::BAD_REQUEST);
        }
        unfinished.keep();
        let uploaded = (Ticket::Uploaded(path.clone()), Instant::now());
        self.tickets.lock().unwrap().insert(id.to_string(), uploaded);
        println!("[Files] Saved {}", path.display());
        Ok(path)
    }

    async fn send(&self, id: &str) -> Option<Response<Body>> {
        let Some(Ticket::Download(path)) = self.look_up(id) else { return None };
        let file = tokio::fs::File::open(&path).await.ok()?;
        let size = file.metadata().await.ok()?.len();
        let name = path.file_name()?.to_string_lossy().into_owned();
        let stream = futures_util::stream::unfold(file, |mut file| async {
            let mut chunk = vec![0; CHUNK_BYTES];
            match file.read(&mut chunk).await {
                Ok(0) => None,
                Ok(n) => {
                    chunk.truncate(n);
                    Some((Ok(chunk), file))
                }
                Err(e) => Some((Err(e), file)),
            }
        });
        Response::builder()
            .header(header::CONTENT_TYPE, crate::http_server::content_type(&name))
            .header(header::CONTENT_LENGTH, size)
            .header(header::CONTENT_DISPOSITION, attachment(&name))
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::from_stream(stream))
            .ok()
    }
}

struct RemoveUnlessKept(Option<PathBuf>);

impl RemoveUnlessKept {
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for RemoveUnlessKept {
    /// Also runs when the phone disconnects halfway, which drops the whole request.
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn write_all(mut file: tokio::fs::File, body: Body) -> Result<(), String> {
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    file.flush().await.map_err(|e| e.to_string())
}

/// Create `name` in `folder`, or "name (1)", "name (2)"… if it exists.
fn create_new(folder: &Path, name: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let mut number = 0;
    loop {
        let path = folder.join(match number {
            0 => name.to_string(),
            n => format!("{stem} ({n}){extension}"),
        });
        match std::fs::File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && number < 9999 => number += 1,
            Err(e) => return Err(e),
        }
    }
}

/// A name Windows accepts, that can't point outside the folder it's put in.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .map(|c| if c.is_control() || r#"<>:"|?*"#.contains(c) { '_' } else { c })
        .collect();
    let mut cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    // Keep the extension when shortening.
    if cleaned.chars().count() > 150 {
        let extension = cleaned.rsplit_once('.').map(|(_, e)| e.to_string());
        let extension = extension.filter(|e| e.chars().count() <= 10);
        cleaned = cleaned.chars().take(130).collect();
        if let Some(extension) = extension {
            cleaned = format!("{cleaned}.{extension}");
        }
    }
    let stem = cleaned.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT");
    if cleaned.is_empty() {
        "file".into()
    } else if device {
        format!("_{cleaned}")
    } else {
        cleaned
    }
}

/// Makes the browser save the file under its own name, whatever characters that has.
fn attachment(name: &str) -> String {
    let encoded: String = name
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("attachment; filename*=UTF-8''{encoded}")
}

/// The files copied on the PC (Ctrl+C in Explorer).
pub fn copied_files() -> Vec<PathBuf> {
    arboard::Clipboard::new().and_then(|mut c| c.get().file_list()).unwrap_or_default()
}

/// Put files on the PC's clipboard, ready to paste.
pub fn copy_files(paths: &[PathBuf]) {
    if let Err(e) = arboard::Clipboard::new().and_then(|mut c| c.set().file_list(paths)) {
        eprintln!("[Files] Could not copy to the clipboard: {e}");
    }
}

#[derive(Clone)]
pub struct FileServer {
    pub files: Arc<Files>,
    /// Ports a remote page may be served from: it can control another PC than the one it's from.
    pub origin_ports: Vec<u16>,
}

impl FileServer {
    fn allow_origin(&self, headers: &HeaderMap, mut resp: Response<Body>) -> Response<Body> {
        let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
        let allowed = discovery_origin(origin, &self.origin_ports).and_then(|o| o.parse().ok());
        if let Some(allowed) = allowed {
            resp.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed);
            let any = header::HeaderValue::from_static("content-type");
            resp.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_HEADERS, any);
        }
        resp
    }
}

fn empty(status: StatusCode) -> Response<Body> {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = status;
    resp
}

pub fn routes(server: FileServer) -> MethodRouter {
    get(|State(s): State<FileServer>, UrlPath(id): UrlPath<String>| async move {
        s.files.send(&id).await.unwrap_or_else(|| empty(StatusCode::NOT_FOUND))
    })
    .post(|State(s): State<FileServer>, UrlPath(id): UrlPath<String>, headers: HeaderMap, body: Body| async move {
        let status = s.files.receive(&id, body).await.map_or_else(|e| e, |_| StatusCode::NO_CONTENT);
        s.allow_origin(&headers, empty(status))
    })
    // Asked first by browsers when the page came from another PC.
    .options(|State(s): State<FileServer>, headers: HeaderMap| async move {
        s.allow_origin(&headers, empty(StatusCode::NO_CONTENT))
    })
    .with_state(server)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for each test, removed afterwards.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("mouse-remote-test-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn names_from_the_phone_are_made_safe() {
        for (name, expected) in [
            ("photo.jpg", "photo.jpg"),
            ("ছবি 1.png", "ছবি 1.png"),
            ("../../Startup/evil.bat", "evil.bat"),
            (r"C:\Windows\x.dll", "x.dll"),
            ("a:b?.txt", "a_b_.txt"),
            ("name. . ", "name"),
            ("..", "file"),
            ("", "file"),
            ("con.txt", "_con.txt"),
            ("COM1", "_COM1"),
            ("common.txt", "common.txt"),
            (".gitignore", ".gitignore"),
        ] {
            assert_eq!(safe_name(name), expected, "{name:?}");
        }
        let long = safe_name(&format!("{}.jpeg", "x".repeat(400)));
        assert!(long.len() < 160 && long.ends_with(".jpeg"));
    }

    #[tokio::test]
    async fn uploads_are_saved_without_overwriting_anything() {
        let folder = Folder::new("upload");
        let files = Files::new(folder.0.clone());
        std::fs::write(folder.0.join("a.txt"), "mine").unwrap();
        let tickets = files.expect_uploads(&["a.txt".into(), "a.txt".into()]);
        for (ticket, text) in tickets.iter().zip(["one", "two"]) {
            files.receive(ticket, Body::from(text)).await.unwrap();
        }
        assert_eq!(folder.names(), ["a (1).txt", "a (2).txt", "a.txt"]);
        assert_eq!(std::fs::read_to_string(folder.0.join("a.txt")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(folder.0.join("a (2).txt")).unwrap(), "two");
        assert_eq!(files.take_uploaded(&tickets), [folder.0.join("a (1).txt"), folder.0.join("a (2).txt")]);
        assert!(files.take_uploaded(&tickets).is_empty(), "used up");
    }

    #[tokio::test]
    async fn a_ticket_takes_one_file_and_others_take_none() {
        let folder = Folder::new("ticket");
        let files = Files::new(folder.0.clone());
        let ticket = files.expect_uploads(&["a.txt".into()]).remove(0);
        files.receive(&ticket, Body::from("one")).await.unwrap();
        assert_eq!(files.receive(&ticket, Body::from("two")).await, Err(StatusCode::NOT_FOUND));
        assert_eq!(files.receive("made-up", Body::from("x")).await, Err(StatusCode::NOT_FOUND));
        assert!(files.send(&ticket).await.is_none(), "an upload ticket doesn't fetch");
        assert_eq!(folder.names(), ["a.txt"]);
    }

    #[tokio::test]
    async fn an_upload_that_breaks_off_leaves_nothing_behind() {
        let folder = Folder::new("broken");
        let files = Files::new(folder.0.clone());
        let ticket = files.expect_uploads(&["a.txt".into()]).remove(0);
        let parts = [Ok("half"), Err(std::io::Error::other("connection lost"))];
        let body = Body::from_stream(futures_util::stream::iter(parts));
        assert_eq!(files.receive(&ticket, body).await, Err(StatusCode::BAD_REQUEST));
        assert!(folder.names().is_empty());
    }

    #[tokio::test]
    async fn offered_files_arrive_complete_under_their_own_name() {
        let folder = Folder::new("download");
        let files = Files::new(folder.0.clone());
        let path = folder.0.join("naïve plan.txt");
        let content = "0123456789".repeat(60_000);
        std::fs::write(&path, &content).unwrap();
        let offered = files.offer(&[path, folder.0.clone(), folder.0.join("missing")]);
        assert_eq!(offered.len(), 1, "folders and missing files are left out");
        assert_eq!((offered[0].name.as_str(), offered[0].size), ("naïve plan.txt", 600_000));

        let resp = files.send(&offered[0].ticket).await.unwrap();
        assert_eq!(resp.headers()[header::CONTENT_LENGTH], "600000");
        assert_eq!(
            resp.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename*=UTF-8''na%C3%AFve%20plan.txt"
        );
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body, content.as_bytes());
        assert!(files.send("made-up").await.is_none());
    }
}
