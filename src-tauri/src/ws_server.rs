use crate::files::{self, Files};
use crate::input_handler::{monitor_to_virtual, InputHandler, MonitorRect, RemoteCommand};
use crate::pairing::{key_from_query, origin_allowed, PairingState};
use crate::screen_stream::{
    spawn_capture, wire_stream_id, CaptureStream, FlowControl, StreamControl,
    StreamQuality, MAX_IN_FLIGHT,
};
use crate::window_manager::{focus_window, list_windows};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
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
/// How often phones hear from the PC even when nothing happens. They reconnect when it goes quiet
/// (mobile/src/ws.ts), because a PC that sleeps or loses its network doesn't say goodbye.
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(3);
/// Drop a phone that stops answering pings (e.g. it left Wi-Fi mid-drag), which releases
/// anything it was holding down.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct WsConfig {
    pub clients: ConnectedClients,
    pub pairing: Arc<PairingState>,
    /// Ports a page may be served from to open the socket (see `origin_allowed`).
    pub origin_ports: Vec<u16>,
    pub files: Arc<Files>,
    /// Where the phone sends files to and fetches them from.
    pub http_port: u16,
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

/// The screen stream a phone is watching.
struct ScreenStream {
    /// What the phone calls it in its acks and offers.
    id: u32,
    token: u64,
    flow: Arc<FlowControl>,
    monitor_index: usize,
    quality: StreamQuality,
    /// Live video, once the phone has asked for it.
    #[cfg(target_os = "windows")]
    video: Option<crate::video::VideoTask>,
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
    // The address the phone knows us by; live video uses the same network.
    let local_ip = stream.local_addr()?.ip();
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
    let mut stream: Option<ScreenStream> = None;
    #[cfg(target_os = "windows")]
    let mut sound: Option<crate::sound::SoundTask> = None;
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
                            RemoteCommand::StartScreenStream { monitor_index, quality } => {
                                let token = streams.start();
                                let flow = Arc::new(FlowControl::new(MAX_IN_FLIGHT));
                                stream = Some(ScreenStream {
                                    id: wire_stream_id(token),
                                    token,
                                    flow: Arc::clone(&flow),
                                    monitor_index,
                                    quality,
                                    #[cfg(target_os = "windows")]
                                    video: None,
                                });
                                spawn_capture(CaptureStream {
                                    streams: Arc::clone(&streams),
                                    token,
                                    flow,
                                    tx: tx.clone(),
                                    monitor_index,
                                    quality,
                                    streamed_monitor: Arc::clone(&streamed_monitor),
                                });
                            }
                            RemoteCommand::StopScreenStream => {
                                streams.stop();
                                stream = None;
                            }
                            RemoteCommand::FrameAck { stream_id } => {
                                // Acks for an older stream (e.g. before a monitor switch) are ignored.
                                if let Some(s) = stream.as_ref().filter(|s| s.id == stream_id) {
                                    s.flow.ack();
                                }
                            }
                            RemoteCommand::VideoOffer { stream_id, sdp } => {
                                let monitor = *streamed_monitor.lock().unwrap();
                                let current = stream.as_mut().filter(|s| s.id == stream_id);
                                let (Some(s), Some(monitor)) = (current, monitor) else { continue };
                                #[cfg(target_os = "windows")]
                                {
                                    s.video = Some(crate::video::start(crate::video::VideoRequest {
                                        streams: Arc::clone(&streams),
                                        token: s.token,
                                        stream_id,
                                        monitor,
                                        monitor_index: s.monitor_index,
                                        quality: s.quality,
                                        tx: tx.clone(),
                                        local_ip,
                                        phone_ip: peer.ip(),
                                        offer: sdp,
                                    }));
                                }
                                #[cfg(not(target_os = "windows"))]
                                {
                                    let _ = (s, monitor, sdp, local_ip);
                                    let msg = json!({ "type": "video_failed", "stream_id": stream_id });
                                    let _ = tx.send(Message::Text(msg.to_string().into())).await;
                                }
                            }
                            #[cfg(target_os = "windows")]
                            RemoteCommand::StartSound => {
                                if sound.is_none() {
                                    sound = Some(crate::sound::start(tx.clone()));
                                }
                            }
                            #[cfg(target_os = "windows")]
                            RemoteCommand::StopSound => sound = None,
                            RemoteCommand::MouseMoveAbs { x, y } => {
                                let monitor = *streamed_monitor.lock().unwrap();
                                let (vx, vy) = monitor_to_virtual(x, y, monitor);
                                if let Err(e) = handler.move_abs(vx, vy) {
                                    eprintln!("[WS] Input error: {}", e);
                                }
                            }
                            other => {
                                if let Some(resp) = process_message(other, &mut handler, &config) {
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
                // The phone's browser answers pings without telling the page, hence the message.
                let _ = tx.try_send(Message::Ping(Default::default()));
                let _ = tx.try_send(Message::Text(r#"{"type":"alive"}"#.into()));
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

fn process_message(
    cmd: RemoteCommand,
    handler: &mut InputHandler,
    config: &WsConfig,
) -> Option<String> {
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

        // ── Files (see files.rs) ──────────────────────────────────────────
        RemoteCommand::SendFiles { names } => Some(
            json!({
                "type": "upload_ready",
                "port": config.http_port,
                "tickets": config.files.expect_uploads(&names),
            })
            .to_string(),
        ),
        RemoteCommand::FilesSent { tickets } => {
            let saved = config.files.take_uploaded(&tickets);
            if !saved.is_empty() {
                files::copy_files(&saved);
            }
            let names: Vec<_> =
                saved.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect();
            Some(json!({ "type": "files_saved", "names": names }).to_string())
        }
        RemoteCommand::GetCopiedFiles => {
            let copied = files::copied_files();
            let offered = config.files.offer(&copied);
            Some(
                json!({
                    "type": "copied_files",
                    "port": config.http_port,
                    "skipped": copied.len() - offered.len(),
                    "files": offered,
                })
                .to_string(),
            )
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
