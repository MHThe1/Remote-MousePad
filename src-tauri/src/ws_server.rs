use crate::input_handler::{monitor_to_virtual, InputHandler, MonitorRect, RemoteCommand};
use crate::pairing::{key_from_query, origin_allowed, PairingState};
use crate::window_manager::{focus_window, list_windows};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{SinkExt, StreamExt};
use image::DynamicImage;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::MissedTickBehavior;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::{accept_hdr_async, tungstenite::Message, WebSocketStream};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

pub type ConnectedClients = Arc<AtomicUsize>;

/// WebSocket close code telling the phone its pairing key is missing, wrong, or was reset.
pub const CLOSE_UNAUTHORIZED: u16 = 4001;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
/// Drop a phone that stops answering pings (e.g. it left Wi-Fi mid-drag), which releases
/// anything it was holding down.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct WsConfig {
    pub clients: ConnectedClients,
    pub pairing: Arc<PairingState>,
    /// Ports a page may be served from to open the socket (see `origin_allowed`).
    pub origin_ports: Vec<u16>,
}

pub async fn start_ws_server(port: u16, config: WsConfig) -> Result<(), BoxError> {
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = TcpListener::bind(addr).await?;
    println!("[WS] Server listening on ws://0.0.0.0:{}", port);

    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let config = config.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(stream, peer, config).await {
                        eprintln!("[WS] Connection error from {}: {}", peer, e);
                    }
                });
            }
            Err(e) => eprintln!("[WS] Accept error: {}", e),
        }
    }
}

/// Counts a phone as connected for exactly as long as this guard lives.
struct ClientGuard(ConnectedClients);

impl ClientGuard {
    fn new(clients: ConnectedClients) -> Self {
        clients.fetch_add(1, Ordering::SeqCst);
        Self(clients)
    }
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers().get(name).and_then(|v| v.to_str().ok())
}

fn unauthorized_frame() -> CloseFrame {
    CloseFrame {
        code: CloseCode::Library(CLOSE_UNAUTHORIZED),
        reason: "unauthorized".into(),
    }
}

/// Wait briefly for the client to acknowledge our close frame, so it receives the close code.
async fn drain_until_closed(ws: &mut WebSocketStream<TcpStream>) {
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(_)) = ws.next().await {}
    })
    .await;
}

async fn handle_connection(
    stream: TcpStream,
    peer: SocketAddr,
    config: WsConfig,
) -> Result<(), BoxError> {
    let mut key_ok = false;
    let mut ws_stream = accept_hdr_async(stream, |req: &Request, resp: Response| {
        let origin = header(req, "origin");
        if !origin_allowed(origin, header(req, "host"), &config.origin_ports) {
            println!("[WS] Rejected {}: origin {:?} not allowed", peer, origin);
            let mut err = ErrorResponse::new(Some("Origin not allowed".into()));
            *err.status_mut() = StatusCode::FORBIDDEN;
            return Err(err);
        }
        key_ok = key_from_query(req.uri().query()).is_some_and(|k| config.pairing.verify(&k));
        Ok(resp)
    })
    .await?;

    if !key_ok {
        println!("[WS] Rejected {}: missing or wrong pairing key", peer);
        // Accept and then close with a distinct code (instead of failing the handshake) so the
        // phone can tell "re-scan the QR code" apart from "PC unreachable".
        let _ = ws_stream.close(Some(unauthorized_frame())).await;
        drain_until_closed(&mut ws_stream).await;
        return Ok(());
    }

    let mut handler = InputHandler::new()?;
    let _client = ClientGuard::new(Arc::clone(&config.clients));
    println!("[WS] Paired device connected: {}", peer);

    let (mut write, mut read) = ws_stream.split();

    // Single writer task; everything else sends through `tx`.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Message>(100);
    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if write.send(msg).await.is_err() {
                break;
            }
        }
    });

    let streams = Arc::new(StreamControl::default());
    let streamed_monitor: Arc<Mutex<Option<MonitorRect>>> = Arc::new(Mutex::new(None));
    let mut pairing_changes = config.pairing.subscribe();
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_seen = Instant::now();

    loop {
        tokio::select! {
            msg = read.next() => {
                let Some(msg) = msg else { break };
                last_seen = Instant::now();
                match msg {
                    Ok(Message::Text(text)) => {
                        let cmd: RemoteCommand = match serde_json::from_str(&text) {
                            Ok(c) => c,
                            Err(e) => {
                                eprintln!("[WS] Invalid command: {} — {}", text, e);
                                continue;
                            }
                        };
                        match cmd {
                            RemoteCommand::StartScreenStream { monitor_index } => {
                                let token = streams.start();
                                tokio::spawn(stream_screen(
                                    Arc::clone(&streams),
                                    token,
                                    tx.clone(),
                                    monitor_index,
                                    Arc::clone(&streamed_monitor),
                                ));
                            }
                            RemoteCommand::StopScreenStream => streams.stop(),
                            RemoteCommand::MouseMoveAbs { x, y } => {
                                let monitor = *streamed_monitor.lock().unwrap();
                                let (vx, vy) = monitor_to_virtual(x, y, monitor);
                                if let Err(e) = handler.move_abs(vx, vy) {
                                    eprintln!("[WS] Input error: {}", e);
                                }
                            }
                            other => {
                                if let Some(resp) = process_message(other, &mut handler) {
                                    let _ = tx.send(Message::Text(resp.into())).await;
                                }
                            }
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    // Pongs answer our heartbeat; tungstenite replies to pings by itself.
                    _ => {}
                }
            }
            _ = heartbeat.tick() => {
                if last_seen.elapsed() > CLIENT_TIMEOUT {
                    println!("[WS] {} stopped responding; disconnecting", peer);
                    break;
                }
                let _ = tx.try_send(Message::Ping(Default::default()));
            }
            Ok(()) = pairing_changes.changed() => {
                println!("[WS] Pairing was reset; disconnecting {}", peer);
                let _ = tx.send(Message::Close(Some(unauthorized_frame()))).await;
                break;
            }
        }
    }

    streams.stop();
    handler.release_all();
    println!("[WS] Disconnected: {}", peer);
    Ok(())
}

fn process_message(cmd: RemoteCommand, handler: &mut InputHandler) -> Option<String> {
    match cmd {
        // ── List all monitors ─────────────────────────────────────────────
        RemoteCommand::GetMonitors => {
            let monitors_info = tokio::task::block_in_place(|| {
                xcap::Monitor::all()
                    .unwrap_or_default()
                    .into_iter()
                    .enumerate()
                    .map(|(i, m)| {
                        json!({
                            "index": i,
                            "name": m.name().unwrap_or_else(|_| format!("Display {}", i + 1)),
                            "width": m.width().unwrap_or(1920),
                            "height": m.height().unwrap_or(1080),
                            "is_primary": m.is_primary().unwrap_or(i == 0),
                        })
                    })
                    .collect::<Vec<_>>()
            });

            let resp = json!({
                "type": "monitors_list",
                "monitors": monitors_info,
            });
            Some(resp.to_string())
        }

        // ── Window management ─────────────────────────────────────────────
        RemoteCommand::GetWindows => {
            let windows = list_windows();
            let resp = json!({
                "type": "windows_list",
                "windows": windows
            });
            Some(resp.to_string())
        }
        RemoteCommand::FocusWindow { id } => {
            focus_window(id);
            None
        }

        // ── Clipboard ─────────────────────────────────────────────────────
        RemoteCommand::SetClipboard { text } => {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(text);
            }
            None
        }
        RemoteCommand::GetClipboard => {
            let mut content = String::new();
            if let Ok(mut cb) = arboard::Clipboard::new() {
                if let Ok(text) = cb.get_text() {
                    content = text;
                }
            }
            let resp = json!({
                "type": "clipboard_text",
                "text": content
            });
            Some(resp.to_string())
        }

        // ── Mouse / keyboard / media / power ──────────────────────────────
        other => {
            if let Err(e) = handler.handle(other) {
                eprintln!("[WS] Input error: {}", e);
            }
            None
        }
    }
}

async fn stream_screen(
    streams: Arc<StreamControl>,
    token: u64,
    tx: tokio::sync::mpsc::Sender<Message>,
    monitor_index: usize,
    streamed_monitor: Arc<Mutex<Option<MonitorRect>>>,
) {
    println!("[WS] Starting screen capture stream (monitor {})...", monitor_index);

    // Look up the monitor in a blocking context (xcap::Monitor is !Send)
    let lookup = tokio::task::spawn_blocking(move || {
        let monitors = xcap::Monitor::all().unwrap_or_default();
        let count = monitors.len();
        let idx = monitor_index.min(count.saturating_sub(1));
        let m = monitors.into_iter().nth(idx)?;
        let name = m.name().unwrap_or_else(|_| format!("Display {}", idx + 1));
        let rect = MonitorRect {
            x: m.x().unwrap_or(0),
            y: m.y().unwrap_or(0),
            width: m.width().unwrap_or(1920),
            height: m.height().unwrap_or(1080),
        };
        Some((idx, count, name, rect))
    })
    .await;

    let Ok(Some((idx, monitor_count, monitor_name, rect))) = lookup else {
        eprintln!("[WS] No monitor available to capture (requested {})", monitor_index);
        return;
    };
    if !streams.is_active(token) {
        return;
    }

    // Absolute mouse moves from the phone are relative to this monitor from now on.
    *streamed_monitor.lock().unwrap() = Some(rect);

    let info_msg = json!({
        "type": "screen_info",
        "width": rect.width,
        "height": rect.height,
        "monitor_index": idx,
        "monitor_name": monitor_name,
        "monitor_count": monitor_count,
    });
    let _ = tx.send(Message::Text(info_msg.to_string().into())).await;

    while streams.is_active(token) {
        let start_time = std::time::Instant::now();

        // Capture + encode entirely in a blocking thread (xcap::Monitor is !Send)
        let frame_result = tokio::task::spawn_blocking(move || -> Option<Vec<u8>> {
            let monitors = xcap::Monitor::all().ok()?;
            let monitor = monitors.into_iter().nth(idx)?;

            let rgba_img = monitor.capture_image().ok()?;

            // Drop alpha channel (JPEG does not support alpha)
            let rgb_img = DynamicImage::ImageRgba8(rgba_img).to_rgb8();

            // Downscale to 960px width to keep frame sizes small (~30-50 KB)
            let resized = if rgb_img.width() > 960 {
                let n_width = 960u32;
                let n_height =
                    (rgb_img.height() as f32 * (960.0 / rgb_img.width() as f32)) as u32;
                image::imageops::resize(
                    &rgb_img,
                    n_width,
                    n_height,
                    image::imageops::FilterType::Triangle,
                )
            } else {
                rgb_img
            };

            // Encode to JPEG with quality 50 via JpegEncoder
            use image::codecs::jpeg::JpegEncoder;
            let mut jpeg_buf = std::io::Cursor::new(Vec::new());
            let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_buf, 50);
            encoder.encode_image(&DynamicImage::ImageRgb8(resized)).ok()?;
            Some(jpeg_buf.into_inner())
        })
        .await;

        // A newer stream (or a stop) may have started while this frame was being captured.
        if !streams.is_active(token) {
            break;
        }

        if let Ok(Some(bytes)) = frame_result {
            let b64_str = STANDARD.encode(&bytes);
            let frame_msg = json!({
                "type": "screen_frame",
                "image": format!("data:image/jpeg;base64,{}", b64_str)
            });
            // try_send drops frames if client is too slow — prevents cumulative lag
            let _ = tx.try_send(Message::Text(frame_msg.to_string().into()));
        }

        // Throttle to ~60 FPS (16ms target frame time)
        let elapsed = start_time.elapsed();
        let frame_delay = std::time::Duration::from_millis(16);
        if elapsed < frame_delay {
            tokio::time::sleep(frame_delay - elapsed).await;
        }
    }

    println!("[WS] Screen capture stream stopped (monitor {}).", idx);
}

/// Each `start()` returns a token; only the stream holding the latest token keeps running.
/// Replaces a shared on/off flag that let an old stream resume when a new one started.
#[derive(Default)]
pub struct StreamControl {
    generation: AtomicU64,
}

impl StreamControl {
    pub fn start(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }
    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }
    pub fn is_active(&self, token: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn started_stream_is_active() {
        let ctl = StreamControl::default();
        let token = ctl.start();
        assert!(ctl.is_active(token));
    }

    #[test]
    fn starting_a_new_stream_deactivates_the_old_one() {
        let ctl = StreamControl::default();
        let old = ctl.start();
        let new = ctl.start();
        assert!(!ctl.is_active(old));
        assert!(ctl.is_active(new));
    }

    #[test]
    fn stop_deactivates_the_current_stream() {
        let ctl = StreamControl::default();
        let token = ctl.start();
        ctl.stop();
        assert!(!ctl.is_active(token));
    }
}
