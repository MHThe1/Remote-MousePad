//! Runs the real servers without the desktop app, on ports that don't clash with an installed
//! copy, to try the phone UI against this PC:
//!
//! `cargo test --release dev_server -- --ignored --nocapture`, then open http://127.0.0.1:19000
//!
//! `MR_DEV_SECONDS` sets how long it stays up (default 60).

use crate::{files, http_server, pairing::PairingState, ws_server};
use std::sync::Arc;
use std::time::Duration;

const HTTP_PORT: u16 = 19000;
const WS_PORT: u16 = 19001;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a manual test server, not a test"]
async fn dev_server() {
    let seconds = std::env::var("MR_DEV_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let pairing = Arc::new(PairingState::load_or_create(None));
    let hello = http_server::Hello {
        name: http_server::computer_name(),
        pairing: Arc::clone(&pairing),
        ws_port: WS_PORT,
        origin_ports: vec![HTTP_PORT],
    };
    // Files from the phone go to a folder of their own instead of the real Downloads.
    let folder = std::env::temp_dir().join("mouse-remote-dev");
    std::fs::create_dir_all(&folder).unwrap();
    let files = Arc::new(files::Files::new(folder));
    let file_server =
        files::FileServer { files: Arc::clone(&files), origin_ports: vec![HTTP_PORT] };
    let config = ws_server::WsConfig {
        clients: Default::default(),
        pairing,
        origin_ports: vec![HTTP_PORT],
        files,
        http_port: HTTP_PORT,
    };
    tokio::select! {
        r = http_server::start_http_server(HTTP_PORT, hello, file_server) => panic!("HTTP server stopped: {r:?}"),
        r = ws_server::start_ws_server(WS_PORT, config) => panic!("WebSocket server stopped: {r:?}"),
        _ = tokio::time::sleep(Duration::from_secs(seconds)) => {}
    }
}
