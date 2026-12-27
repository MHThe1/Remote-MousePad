//! Screen streaming. Each stream gets a dedicated capture thread that keeps its monitor open,
//! sends JPEG frames as binary WebSocket messages, and only captures while the phone has
//! acknowledged enough earlier frames, so at most `MAX_IN_FLIGHT` frames are ever queued and
//! latency can't build up on slow Wi-Fi. Unchanged screens aren't re-encoded or re-sent.

use crate::cursor::{spawn_tracker, CursorTracker};
use crate::input_handler::MonitorRect;
use image::buffer::ConvertBuffer;
use image::codecs::jpeg::JpegEncoder;
use image::{RgbImage, RgbaImage};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// First byte of a binary frame message.
pub const FRAME_KIND_JPEG: u8 = 1;
/// Frames the server may send before the phone acknowledges one.
pub const MAX_IN_FLIGHT: u32 = 2;
/// Frame rate cap (~30 fps).
const MIN_FRAME_INTERVAL: Duration = Duration::from_millis(33);
/// How often to look for changes while the screen is static.
const IDLE_POLL: Duration = Duration::from_millis(100);
/// How long to wait for an ack before re-checking whether the stream was stopped.
const CREDIT_WAIT: Duration = Duration::from_millis(200);

/// Frame size and JPEG quality for the Screen tab, chosen in the phone's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamQuality {
    /// Smaller frames for weak Wi-Fi.
    Saver,
    /// The original setting: 960 px wide at JPEG quality 50 (about 30-60 KB per frame).
    #[default]
    Balanced,
    /// Larger, cleaner frames so zooming in stays readable; uses more bandwidth.
    Sharp,
}

impl StreamQuality {
    /// Frames wider than this are scaled down (never up).
    pub fn max_width(self) -> u32 {
        match self {
            StreamQuality::Saver => 640,
            StreamQuality::Balanced => 960,
            StreamQuality::Sharp => 1600,
        }
    }

    pub fn jpeg_quality(self) -> u8 {
        match self {
            StreamQuality::Saver => 40,
            StreamQuality::Balanced => 50,
            StreamQuality::Sharp => 70,
        }
    }
}

/// Each `start()` returns a token; only the stream holding the latest token keeps running.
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

/// Credits for frames the phone is ready to receive. The capture thread takes one per frame
/// sent; the phone returns one by acknowledging a frame after drawing it.
pub struct FlowControl {
    credits: Mutex<u32>,
    ready: Condvar,
}

impl FlowControl {
    pub fn new(initial: u32) -> Self {
        Self {
            credits: Mutex::new(initial.min(MAX_IN_FLIGHT)),
            ready: Condvar::new(),
        }
    }

    pub fn ack(&self) {
        let mut credits = self.credits.lock().unwrap();
        *credits = (*credits + 1).min(MAX_IN_FLIGHT);
        self.ready.notify_one();
    }

    /// Wait up to `timeout` for a credit and take it. Returns false on timeout.
    pub fn take(&self, timeout: Duration) -> bool {
        let credits = self.credits.lock().unwrap();
        let (mut credits, _) = self
            .ready
            .wait_timeout_while(credits, timeout, |c| *c == 0)
            .unwrap();
        if *credits == 0 {
            return false;
        }
        *credits -= 1;
        true
    }
}

/// Remembers the last frame sent so an unchanged screen isn't encoded or sent again.
#[derive(Default)]
pub struct ChangeDetector {
    previous: Option<Vec<u8>>,
}

impl ChangeDetector {
    pub fn is_same(&self, raw: &[u8]) -> bool {
        self.previous.as_deref() == Some(raw)
    }

    pub fn remember(&mut self, raw: Vec<u8>) {
        self.previous = Some(raw);
    }
}

/// Downscale to at most `max_width` (keeping the aspect ratio) and encode as JPEG.
pub fn encode_frame(image: &RgbaImage, max_width: u32, quality: u8) -> image::ImageResult<Vec<u8>> {
    // Scale first, then drop alpha: converting the full-size capture is wasted work.
    let rgb: RgbImage = if image.width() > max_width {
        let height = (u64::from(image.height()) * u64::from(max_width) / u64::from(image.width()))
            .max(1) as u32;
        image::imageops::thumbnail(image, max_width, height).convert()
    } else {
        image.convert()
    };
    let mut jpeg = Vec::with_capacity(64 * 1024);
    JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&rgb)?;
    Ok(jpeg)
}

/// Binary frame message: [kind: u8][stream id: u32 big-endian][JPEG bytes].
pub fn frame_message(stream_id: u32, jpeg: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(5 + jpeg.len());
    msg.push(FRAME_KIND_JPEG);
    msg.extend_from_slice(&stream_id.to_be_bytes());
    msg.extend_from_slice(jpeg);
    msg
}

/// The stream id the phone sees (in `screen_info`, frame headers and acks).
pub fn wire_stream_id(token: u64) -> u32 {
    token as u32
}

pub struct CaptureStream {
    pub streams: Arc<StreamControl>,
    pub token: u64,
    pub flow: Arc<FlowControl>,
    pub tx: mpsc::Sender<Message>,
    pub monitor_index: usize,
    pub quality: StreamQuality,
    /// Where absolute mouse moves from the phone are mapped to.
    pub streamed_monitor: Arc<Mutex<Option<MonitorRect>>>,
}

/// Start capturing on a dedicated thread (xcap monitors can't move between threads).
pub fn spawn_capture(stream: CaptureStream) {
    let spawned = std::thread::Builder::new()
        .name("screen-capture".into())
        .spawn(move || capture_loop(stream));
    if let Err(e) = spawned {
        eprintln!("[Stream] Could not start capture thread: {}", e);
    }
}

fn capture_loop(s: CaptureStream) {
    let monitors = xcap::Monitor::all().unwrap_or_default();
    let monitor_count = monitors.len();
    let idx = s.monitor_index.min(monitor_count.saturating_sub(1));
    let Some(monitor) = monitors.into_iter().nth(idx) else {
        eprintln!("[Stream] No monitor available to capture (requested {})", s.monitor_index);
        return;
    };
    let rect = MonitorRect {
        x: monitor.x().unwrap_or(0),
        y: monitor.y().unwrap_or(0),
        width: monitor.width().unwrap_or(1920),
        height: monitor.height().unwrap_or(1080),
    };
    if !s.streams.is_active(s.token) {
        return;
    }
    *s.streamed_monitor.lock().unwrap() = Some(rect);
    keep_display_on();

    let stream_id = wire_stream_id(s.token);
    let info = json!({
        "type": "screen_info",
        "stream_id": stream_id,
        "width": rect.width,
        "height": rect.height,
        "monitor_index": idx,
        "monitor_name": monitor.name().unwrap_or_else(|_| format!("Display {}", idx + 1)),
        "monitor_count": monitor_count,
    });
    if s.tx.blocking_send(Message::Text(info.to_string().into())).is_err() {
        return;
    }
    println!("[Stream] Started stream {} (monitor {}, {:?})", stream_id, idx, s.quality);
    spawn_tracker(CursorTracker {
        streams: Arc::clone(&s.streams),
        token: s.token,
        tx: s.tx.clone(),
        monitor: rect,
    });

    let mut monitor = monitor;
    let frames = FrameLoop {
        streams: s.streams,
        token: s.token,
        flow: s.flow,
        tx: s.tx,
        stream_id,
        quality: s.quality,
    };
    stream_frames(&mut monitor, &frames);
    println!("[Stream] Stopped stream {}", stream_id);
}

/// A display that switches itself off can't be captured, so it stays on while someone is watching.
/// Windows forgets this when the calling thread ends, which for this one is when the stream does.
fn keep_display_on() {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
        };
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }
}

/// Where frames come from: a monitor in the app, a fake screen in tests.
pub trait FrameSource {
    fn capture(&mut self) -> Result<RgbaImage, String>;
}

impl FrameSource for xcap::Monitor {
    fn capture(&mut self) -> Result<RgbaImage, String> {
        self.capture_image().map_err(|e| e.to_string())
    }
}

/// Everything the frame loop needs to send one stream's frames.
pub struct FrameLoop {
    pub streams: Arc<StreamControl>,
    pub token: u64,
    pub flow: Arc<FlowControl>,
    pub tx: mpsc::Sender<Message>,
    pub stream_id: u32,
    pub quality: StreamQuality,
}

impl FrameLoop {
    fn active(&self) -> bool {
        self.streams.is_active(self.token)
    }

    /// Windows is hiding the screen from us (lock screen, admin prompt), or has stopped doing so.
    fn report_blocked(&self, blocked: bool) {
        let msg = json!({ "type": "screen_blocked", "stream_id": self.stream_id, "blocked": blocked });
        let _ = self.tx.blocking_send(Message::Text(msg.to_string().into()));
    }

    /// The monitor changed size, so nothing the phone knows about it holds any more. It answers
    /// by starting a new stream.
    fn report_ended(&self) {
        let msg = json!({ "type": "stream_ended", "stream_id": self.stream_id });
        let _ = self.tx.blocking_send(Message::Text(msg.to_string().into()));
    }
}

/// Send frames until the stream stops: one per credit from the phone, only when the screen
/// changed, and no more often than `MIN_FRAME_INTERVAL`.
pub fn stream_frames(source: &mut impl FrameSource, f: &FrameLoop) {
    let mut detector = ChangeDetector::default();
    let mut capture_failing = false;
    let mut size = None;
    let mut last_capture: Option<Instant> = None;
    while f.active() {
        // Wait until the phone has drawn enough earlier frames.
        if !f.flow.take(CREDIT_WAIT) {
            continue;
        }
        // Cap the rate by spacing capture *starts*: capture and encode time counts toward the
        // interval instead of being added to it, and a captured frame goes out immediately.
        if let Some(rest) = last_capture.and_then(|t| MIN_FRAME_INTERVAL.checked_sub(t.elapsed())) {
            std::thread::sleep(rest);
        }
        last_capture = Some(Instant::now());
        let Some(jpeg) = next_changed_frame(source, f, &mut detector, &mut capture_failing, &mut size)
        else {
            break; // stream stopped, or the monitor changed
        };
        let frame = Message::Binary(frame_message(f.stream_id, &jpeg).into());
        if f.tx.blocking_send(frame).is_err() {
            break; // connection closed
        }
    }
}

/// Capture until the screen differs from the last frame sent, then return it as JPEG.
/// Returns None once the stream is no longer active or the screen is no longer `size`.
fn next_changed_frame(
    source: &mut impl FrameSource,
    f: &FrameLoop,
    detector: &mut ChangeDetector,
    capture_failing: &mut bool,
    size: &mut Option<(u32, u32)>,
) -> Option<Vec<u8>> {
    loop {
        if !f.active() {
            return None;
        }
        let image = match source.capture() {
            Ok(image) => {
                if *capture_failing {
                    *capture_failing = false;
                    f.report_blocked(false);
                }
                image
            }
            Err(e) => {
                // e.g. the lock screen or a UAC prompt; tell the phone, then keep trying quietly.
                if !*capture_failing {
                    eprintln!("[Stream] Capture failed: {}", e);
                    *capture_failing = true;
                    f.report_blocked(true);
                }
                std::thread::sleep(IDLE_POLL);
                continue;
            }
        };
        if *size.get_or_insert(image.dimensions()) != image.dimensions() {
            f.report_ended();
            return None;
        }
        if detector.is_same(image.as_raw()) {
            std::thread::sleep(IDLE_POLL);
            continue;
        }
        match encode_frame(&image, f.quality.max_width(), f.quality.jpeg_quality()) {
            Ok(jpeg) => {
                detector.remember(image.into_raw());
                return f.active().then_some(jpeg);
            }
            Err(e) => {
                eprintln!("[Stream] Encode failed: {}", e);
                std::thread::sleep(IDLE_POLL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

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

    #[test]
    fn flow_allows_only_the_initial_credits_without_acks() {
        let flow = FlowControl::new(2);
        assert!(flow.take(Duration::ZERO));
        assert!(flow.take(Duration::ZERO));
        assert!(!flow.take(Duration::from_millis(20)));
    }

    #[test]
    fn ack_returns_a_credit() {
        let flow = FlowControl::new(1);
        assert!(flow.take(Duration::ZERO));
        flow.ack();
        assert!(flow.take(Duration::ZERO));
    }

    #[test]
    fn credits_never_exceed_the_in_flight_limit() {
        let flow = FlowControl::new(0);
        for _ in 0..10 {
            flow.ack();
        }
        for _ in 0..MAX_IN_FLIGHT {
            assert!(flow.take(Duration::ZERO));
        }
        assert!(!flow.take(Duration::ZERO));
    }

    #[test]
    fn waiting_take_wakes_up_when_the_phone_acks() {
        let flow = Arc::new(FlowControl::new(0));
        let acker = Arc::clone(&flow);
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            acker.ack();
        });
        assert!(flow.take(Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(2), "woke on ack, not timeout");
        handle.join().unwrap();
    }

    #[test]
    fn change_detector_reports_new_and_repeated_frames() {
        let mut detector = ChangeDetector::default();
        assert!(!detector.is_same(&[1, 2, 3]), "nothing sent yet");
        detector.remember(vec![1, 2, 3]);
        assert!(detector.is_same(&[1, 2, 3]));
        assert!(!detector.is_same(&[1, 2, 4]));
        detector.remember(vec![1, 2, 4]);
        assert!(detector.is_same(&[1, 2, 4]));
    }

    fn gradient(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255]))
    }

    #[test]
    fn large_frames_are_downscaled_keeping_aspect_ratio() {
        let jpeg = encode_frame(&gradient(1920, 1080), 960, 50).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "JPEG start marker");
        let decoded = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (960, 540));
    }

    #[test]
    fn small_frames_are_not_upscaled() {
        let jpeg = encode_frame(&gradient(800, 600), 960, 50).unwrap();
        let decoded = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (800, 600));
    }

    #[test]
    fn frame_message_has_kind_stream_id_and_jpeg() {
        let msg = frame_message(0x0102_0304, &[0xFF, 0xD8, 0xAA]);
        assert_eq!(msg, vec![FRAME_KIND_JPEG, 1, 2, 3, 4, 0xFF, 0xD8, 0xAA]);
    }

    // ── The capture loop, driven by fake screens ─────────────────────────

    /// A screen whose content changes on every capture (or never, if `changing` is false),
    /// and whose capture takes `delay` (real captures take tens of milliseconds).
    struct FakeScreen {
        changing: bool,
        captures: u8,
        delay: Duration,
        size: (u32, u32),
        /// Captures that fail before the first one works (a locked PC).
        failures: u32,
        /// Doubles in size after this many captures (a new resolution).
        grows_after: Option<u8>,
    }

    impl FakeScreen {
        fn new(changing: bool) -> Self {
            Self { changing, captures: 0, delay: Duration::ZERO, size: (16, 9), failures: 0, grows_after: None }
        }
    }

    impl FrameSource for FakeScreen {
        fn capture(&mut self) -> Result<RgbaImage, String> {
            std::thread::sleep(self.delay);
            if self.failures > 0 {
                self.failures -= 1;
                return Err("access denied".into());
            }
            if self.changing {
                self.captures = self.captures.wrapping_add(1);
            }
            if self.grows_after == Some(self.captures) {
                self.size = (self.size.0 * 2, self.size.1 * 2);
            }
            let shade = self.captures;
            Ok(RgbaImage::from_pixel(self.size.0, self.size.1, image::Rgba([shade, 0, 0, 255])))
        }
    }

    struct Harness {
        streams: Arc<StreamControl>,
        flow: Arc<FlowControl>,
        rx: mpsc::Receiver<Message>,
        thread: std::thread::JoinHandle<()>,
    }

    fn run(changing: bool) -> Harness {
        run_screen(FakeScreen::new(changing))
    }

    fn run_screen(screen: FakeScreen) -> Harness {
        run_with_quality(screen, StreamQuality::Balanced)
    }

    fn run_with_quality(mut screen: FakeScreen, quality: StreamQuality) -> Harness {
        let streams = Arc::new(StreamControl::default());
        let token = streams.start();
        let flow = Arc::new(FlowControl::new(MAX_IN_FLIGHT));
        let (tx, rx) = mpsc::channel(100);
        let frames = FrameLoop {
            streams: Arc::clone(&streams),
            token,
            flow: Arc::clone(&flow),
            tx,
            stream_id: 42,
            quality,
        };
        let thread = std::thread::spawn(move || stream_frames(&mut screen, &frames));
        Harness { streams, flow, rx, thread }
    }

    /// Collect every frame that arrives within `window`.
    fn frames_within(rx: &mut mpsc::Receiver<Message>, window: Duration) -> Vec<Vec<u8>> {
        let deadline = Instant::now() + window;
        let mut frames = Vec::new();
        while Instant::now() < deadline {
            match rx.try_recv() {
                Ok(Message::Binary(data)) => frames.push(data.to_vec()),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        frames
    }

    /// Wait for the first frame, failing the test if none arrives within `timeout`.
    fn first_frame(rx: &mut mpsc::Receiver<Message>, timeout: Duration) -> Vec<u8> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            match rx.try_recv() {
                Ok(Message::Binary(data)) => return data.to_vec(),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        panic!("no frame within {timeout:?}");
    }

    fn stop(h: Harness) {
        h.streams.stop();
        h.thread.join().unwrap();
    }

    #[test]
    fn without_acks_only_the_in_flight_limit_is_sent() {
        let mut h = run(true);
        // Unthrottled, a changing screen would produce ~15 frames in this window.
        let frames = frames_within(&mut h.rx, Duration::from_millis(500));
        assert_eq!(frames.len(), MAX_IN_FLIGHT as usize);
        stop(h);
    }

    #[test]
    fn each_ack_lets_exactly_one_more_frame_through() {
        let mut h = run(true);
        frames_within(&mut h.rx, Duration::from_millis(300));
        h.flow.ack();
        assert_eq!(frames_within(&mut h.rx, Duration::from_millis(400)).len(), 1);
        stop(h);
    }

    #[test]
    fn frames_carry_the_stream_id_and_a_jpeg() {
        let mut h = run(true);
        let frames = frames_within(&mut h.rx, Duration::from_millis(300));
        assert_eq!(&frames[0][..7], &[FRAME_KIND_JPEG, 0, 0, 0, 42, 0xFF, 0xD8]);
        stop(h);
    }

    #[test]
    fn a_static_screen_is_sent_once() {
        let mut h = run(false);
        for _ in 0..10 {
            h.flow.ack();
        }
        assert_eq!(frames_within(&mut h.rx, Duration::from_millis(500)).len(), 1);
        stop(h);
    }

    /// Count frames over `window` while acking each one immediately, like a fast phone.
    fn frames_with_instant_acks(h: &mut Harness, window: Duration) -> usize {
        let deadline = Instant::now() + window;
        let mut count = 0;
        while Instant::now() < deadline {
            match h.rx.try_recv() {
                Ok(Message::Binary(_)) => {
                    count += 1;
                    h.flow.ack();
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        count
    }

    #[test]
    fn the_frame_cap_overlaps_slow_captures_instead_of_adding_to_them() {
        // 60 ms per capture: ~16 fps if the 33 ms cap overlaps it, ~11 fps if it's added on.
        let mut h = run_screen(FakeScreen { delay: Duration::from_millis(60), ..FakeScreen::new(true) });
        let frames = frames_with_instant_acks(&mut h, Duration::from_secs(1));
        assert!(frames >= 14, "only {frames} frames in 1 s");
        stop(h);
    }

    #[test]
    fn fast_captures_are_capped_near_30_fps() {
        let mut h = run(true);
        let frames = frames_with_instant_acks(&mut h, Duration::from_secs(1));
        assert!((25..=32).contains(&frames), "{frames} frames in 1 s");
        stop(h);
    }

    #[test]
    fn balanced_quality_is_the_original_960px_at_50() {
        assert_eq!(StreamQuality::default(), StreamQuality::Balanced);
        assert_eq!((StreamQuality::Balanced.max_width(), StreamQuality::Balanced.jpeg_quality()), (960, 50));
    }

    #[test]
    fn saver_is_smaller_and_sharp_is_larger_than_balanced() {
        assert_eq!((StreamQuality::Saver.max_width(), StreamQuality::Saver.jpeg_quality()), (640, 40));
        assert_eq!((StreamQuality::Sharp.max_width(), StreamQuality::Sharp.jpeg_quality()), (1600, 70));
    }

    #[test]
    fn frames_use_the_requested_quality() {
        for (quality, width) in [(StreamQuality::Saver, 640), (StreamQuality::Sharp, 1600)] {
            let screen = FakeScreen { size: (1920, 1080), ..FakeScreen::new(true) };
            let mut h = run_with_quality(screen, quality);
            // Full-HD frames take ~1 s to scale and encode in unoptimised test builds.
            let frame = first_frame(&mut h.rx, Duration::from_secs(10));
            let decoded = image::load_from_memory(&frame[5..]).unwrap();
            assert_eq!(decoded.width(), width, "{quality:?}");
            stop(h);
        }
    }

    #[test]
    fn the_phone_is_told_once_when_the_screen_is_blocked_and_when_it_is_back() {
        let mut h = run_screen(FakeScreen { failures: 3, ..FakeScreen::new(false) });
        std::thread::sleep(Duration::from_millis(800));
        let mut seen = Vec::new();
        while let Ok(msg) = h.rx.try_recv() {
            seen.push(match msg {
                Message::Text(t) => {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                    assert_eq!((v["type"].as_str(), v["stream_id"].as_u64()), (Some("screen_blocked"), Some(42)));
                    if v["blocked"] == true { "blocked" } else { "back" }
                }
                _ => "frame",
            });
        }
        assert_eq!(seen, ["blocked", "back", "frame"]);
        stop(h);
    }

    #[test]
    fn a_new_resolution_ends_the_stream_and_the_phone_is_told() {
        let mut h = run_screen(FakeScreen { grows_after: Some(2), ..FakeScreen::new(true) });
        h.thread.join().unwrap();
        assert!(matches!(h.rx.try_recv(), Ok(Message::Binary(_))), "one frame at the old size");
        let Ok(Message::Text(text)) = h.rx.try_recv() else { panic!("expected a message") };
        assert_eq!(text.as_str(), r#"{"stream_id":42,"type":"stream_ended"}"#);
    }

    #[test]
    fn stopping_ends_the_capture_thread_even_while_waiting_for_acks() {
        let mut h = run(true);
        frames_within(&mut h.rx, Duration::from_millis(200)); // now blocked on credits
        let started = Instant::now();
        stop(h);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
