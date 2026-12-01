//! Serves the phone UI. The built `mobile/dist` folder is compiled into the executable, so an
//! installed copy of MouseRemote can serve it with no files next to the .exe. Debug builds read
//! the folder from disk at runtime instead (rust-embed's default), so rebuilding the phone UI
//! doesn't require recompiling the app.

use axum::body::Body;
use axum::http::{header, Response, StatusCode, Uri};
use axum::Router;
use rust_embed::RustEmbed;
use std::borrow::Cow;
use std::net::SocketAddr;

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

pub async fn start_http_server(port: u16) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if MobileAssets::get("index.html").is_none() {
        eprintln!("[HTTP] Phone UI is missing: run `npm run build` in mobile/ and rebuild");
    }

    let app = Router::new().fallback(serve_asset);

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
