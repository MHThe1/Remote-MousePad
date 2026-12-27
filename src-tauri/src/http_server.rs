//! Serves the phone UI. The built `mobile/dist` folder is compiled into the executable, so an
//! installed copy of MouseRemote can serve it with no files next to the .exe. Debug builds read
//! the folder from disk at runtime instead (rust-embed's default), so rebuilding the phone UI
//! doesn't require recompiling the app.

use crate::files::{self, FileServer};
use crate::pairing::{discovery_origin, format_key, PairingState};
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, Response, StatusCode, Uri};
use axum::routing::get;
use axum::Router;
use rust_embed::RustEmbed;
use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::Arc;

/// What `/api/hello` tells phones: lets them find this PC on the network and pair with it.
#[derive(Clone)]
pub struct Hello {
    pub name: String,
    pub pairing: Arc<PairingState>,
    pub ws_port: u16,
    /// Ports a remote page may be served from (see `discovery_origin`).
    pub origin_ports: Vec<u16>,
}

/// Name shown to phones in the list of PCs.
pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "This PC".to_string())
}

/// JSON answer to `/api/hello`. Pairing needs no confirmation: any MouseRemote remote on the
/// local network gets the key. Websites can't read it (no CORS header for them).
pub fn hello_response(origin: Option<&str>, hello: &Hello) -> Response<Body> {
    let body = serde_json::json!({
        "app": "MouseRemote",
        "version": env!("CARGO_PKG_VERSION"),
        "name": hello.name,
        "ws_port": hello.ws_port,
        "key": format_key(&hello.pairing.key()),
    });
    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::VARY, "Origin");
    if let Some(allowed) = discovery_origin(origin, &hello.origin_ports) {
        resp = resp.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed);
    }
    resp.body(Body::from(body.to_string())).unwrap()
}

async fn serve_hello(State(hello): State<Hello>, headers: HeaderMap) -> Response<Body> {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    hello_response(origin, &hello)
}

#[derive(RustEmbed)]
#[folder = "../mobile/dist/"]
#[allow_missing = true]
struct MobileAssets;

const MISSING_UI_MESSAGE: &str =
    "MouseRemote's phone UI isn't built. Run `npm run build` in the mobile/ folder, then rebuild the app.";

/// Map a request path to a file in the phone UI, or None if it could escape the folder.
pub fn asset_path(uri_path: &str) -> Option<String> {
    let path = uri_path.trim_start_matches('/');
    if path.contains('\\') || path.split('/').any(|segment| segment == "..") {
        return None;
    }
    Some(if path.is_empty() { "index.html".to_string() } else { path.to_string() })
}

pub fn content_type(path: &str) -> String {
    mime_guess::from_path(path).first_or_octet_stream().to_string()
}

/// Vite puts content-hashed files under assets/, so they never change; everything else
/// (index.html, manifest) must be revalidated so phones pick up a new version after an update.
pub fn cache_control(path: &str) -> &'static str {
    if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

fn plain_response(status: StatusCode, text: &'static str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(text))
        .unwrap()
}

/// Build the response for `uri_path`, reading files through `lookup`.
pub fn asset_response(
    uri_path: &str,
    lookup: impl Fn(&str) -> Option<Cow<'static, [u8]>>,
) -> Response<Body> {
    let Some(path) = asset_path(uri_path) else {
        return plain_response(StatusCode::NOT_FOUND, "Not found");
    };
    match lookup(&path) {
        Some(data) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type(&path))
            .header(header::CACHE_CONTROL, cache_control(&path))
            .body(Body::from(data.into_owned()))
            .unwrap(),
        None if lookup("index.html").is_none() => {
            plain_response(StatusCode::SERVICE_UNAVAILABLE, MISSING_UI_MESSAGE)
        }
        None => plain_response(StatusCode::NOT_FOUND, "Not found"),
    }
}

async fn serve_asset(uri: Uri) -> Response<Body> {
    asset_response(uri.path(), |p| MobileAssets::get(p).map(|f| f.data))
}

pub async fn start_http_server(
    port: u16,
    hello: Hello,
    file_server: FileServer,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if MobileAssets::get("index.html").is_none() {
        eprintln!("[HTTP] Phone UI is missing: run `npm run build` in mobile/ and rebuild");
    }

    let app = Router::new()
        .route("/api/hello", get(serve_hello))
        .with_state(hello)
        .route(files::ROUTE, files::routes(file_server))
        .fallback(serve_asset);

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    println!("[HTTP] Mobile PWA available at http://0.0.0.0:{}", port);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_dist(path: &str) -> Option<Cow<'static, [u8]>> {
        // A `..` path must never reach the lookup.
        assert!(!path.contains(".."), "lookup called with unsafe path {path}");
        match path {
            "index.html" => Some(Cow::Borrowed(b"<!doctype html>phone ui")),
            "assets/index-abc123.js" => Some(Cow::Borrowed(b"console.log(1)")),
            "manifest.json" => Some(Cow::Borrowed(b"{}")),
            _ => None,
        }
    }

    fn header_value(resp: &Response<Body>, name: header::HeaderName) -> String {
        resp.headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default()
    }

    async fn body_text(resp: Response<Body>) -> String {
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    fn test_hello() -> Hello {
        Hello {
            name: "DESKTOP-TEST".into(),
            pairing: Arc::new(PairingState::load_or_create(None)),
            ws_port: 9001,
            origin_ports: vec![9000],
        }
    }

    #[tokio::test]
    async fn hello_returns_the_name_key_and_port_uncached() {
        let hello = test_hello();
        let resp = hello_response(None, &hello);
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(header_value(&resp, header::CONTENT_TYPE).starts_with("application/json"));
        assert_eq!(header_value(&resp, header::CACHE_CONTROL), "no-store");
        let json: serde_json::Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(json["app"], "MouseRemote");
        assert_eq!(json["name"], "DESKTOP-TEST");
        assert_eq!(json["ws_port"], 9001);
        assert_eq!(json["key"], format_key(&hello.pairing.key()));
    }

    #[test]
    fn hello_is_shared_with_remote_pages_on_the_network() {
        let resp = hello_response(Some("http://192.168.0.20:9000"), &test_hello());
        assert_eq!(header_value(&resp, header::ACCESS_CONTROL_ALLOW_ORIGIN), "http://192.168.0.20:9000");
    }

    #[test]
    fn hello_is_not_shared_with_websites() {
        let resp = hello_response(Some("https://evil.example"), &test_hello());
        assert_eq!(header_value(&resp, header::ACCESS_CONTROL_ALLOW_ORIGIN), "");
    }

    #[test]
    fn root_maps_to_index_html() {
        assert_eq!(asset_path("/").as_deref(), Some("index.html"));
        assert_eq!(asset_path("").as_deref(), Some("index.html"));
    }

    #[test]
    fn nested_paths_drop_the_leading_slash() {
        assert_eq!(asset_path("/assets/index-abc123.js").as_deref(), Some("assets/index-abc123.js"));
    }

    #[test]
    fn paths_that_could_escape_the_folder_are_refused() {
        assert_eq!(asset_path("/../Cargo.toml"), None);
        assert_eq!(asset_path("/assets/../../secret"), None);
        assert_eq!(asset_path("/assets\\..\\secret"), None);
    }

    #[test]
    fn content_types_follow_the_extension() {
        assert!(content_type("index.html").starts_with("text/html"));
        assert!(content_type("assets/index-abc123.js").contains("javascript"));
        assert!(content_type("assets/index-abc123.css").starts_with("text/css"));
        assert_eq!(content_type("favicon.svg"), "image/svg+xml");
    }

    #[test]
    fn hashed_assets_are_cached_forever_and_the_rest_revalidated() {
        assert!(cache_control("assets/index-abc123.js").contains("immutable"));
        assert_eq!(cache_control("index.html"), "no-cache");
        assert_eq!(cache_control("manifest.json"), "no-cache");
    }

    #[tokio::test]
    async fn serves_index_for_root() {
        let resp = asset_response("/", fake_dist);
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(header_value(&resp, header::CONTENT_TYPE).starts_with("text/html"));
        assert_eq!(header_value(&resp, header::CACHE_CONTROL), "no-cache");
        assert_eq!(body_text(resp).await, "<!doctype html>phone ui");
    }

    #[tokio::test]
    async fn serves_hashed_asset_with_long_cache() {
        let resp = asset_response("/assets/index-abc123.js", fake_dist);
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(header_value(&resp, header::CACHE_CONTROL).contains("immutable"));
        assert_eq!(body_text(resp).await, "console.log(1)");
    }

    #[test]
    fn unknown_file_is_404() {
        assert_eq!(asset_response("/nope.png", fake_dist).status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn traversal_attempt_is_404_without_touching_the_lookup() {
        assert_eq!(asset_response("/../Cargo.toml", fake_dist).status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn missing_build_explains_how_to_fix_it() {
        let resp = asset_response("/", |_| None);
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(body_text(resp).await.contains("npm run build"));
    }
}
