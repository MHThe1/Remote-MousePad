//! Live video of the screen: captured, turned into H.264 and sent to the phone over WebRTC.
//!
//! The JPEG stream (screen_stream.rs) always starts first and keeps going until the phone shows
//! video, so the picture is there at once and stays there on networks or phones that can't do
//! this. The phone asks for video with an offer over the WebSocket; from then on everything
//! travels straight to it over UDP, where a lost packet doesn't hold up the ones behind it.

mod capture;
mod h264;
mod nv12;
mod sdp;
mod timer;

use crate::input_handler::MonitorRect;
use crate::screen_stream::{StreamControl, StreamQuality};
use capture::{Grab, ScreenSource};
use h264::{Encoder, MediaFoundation, Profile, Settings};
use nv12::{video_size, Nv12};
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use timer::PreciseTimer;
use str0m::bwe::{Bitrate, BweKind};
use str0m::format::Codec;
use str0m::media::{Direction, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{Extension, VideoColorSpace};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Give up (and leave the phone on JPEG) if the phone can't be reached by then.
const CONNECT_PATIENCE: Duration = Duration::from_secs(8);
/// What the encoder starts at until the network has been measured.
const FIRST_BITRATE: u32 = 6_000_000;
const MIN_BITRATE: u32 = 600_000;
/// Once the screen stops changing, the last picture is sent this many more times: each one adds
/// detail, so text that was blurred by movement sharpens within a fraction of a second.
const POLISH_FRAMES: u32 = 12;
/// While more than this much video is still waiting to be sent, no new pictures are taken: on a
/// connection that suddenly got slower they would only arrive late.
const MAX_BACKLOG: Duration = Duration::from_millis(100);
/// Widest picture worth sending below each bitrate. An encoder can only compress so far: with
/// less than this, one change of the whole screen would take seconds to arrive at full size.
const WIDTH_STEPS: [(u32, usize); 2] = [(1_000_000, 960), (2_000_000, 1280)];
/// How long the connection must have been fast enough before the picture gets bigger again.
const GROW_AFTER: Duration = Duration::from_secs(3);
/// How long to wait for a change before checking for other work (keyframe requests, stopping).
const IDLE_WAIT: Duration = Duration::from_millis(50);

/// Size limit, frame rate and peak bitrate for each quality setting.
fn limits(quality: StreamQuality) -> (usize, u32, u32) {
    match quality {
        StreamQuality::Saver => (1280, 30, 3_000_000),
        StreamQuality::Balanced => (1920, 60, 12_000_000),
        StreamQuality::Sharp => (3840, 60, 30_000_000),
    }
}

fn widest_for(bitrate: u32) -> usize {
    WIDTH_STEPS.iter().find(|(below, _)| bitrate < *below).map_or(usize::MAX, |(_, width)| *width)
}

/// Fits the picture's width to the connection: smaller at once, bigger only when it lasts.
struct WidthLimit {
    current: usize,
    /// Since when a bigger picture would have been possible.
    room_since: Option<Instant>,
}

impl WidthLimit {
    fn new(bitrate: u32) -> Self {
        Self { current: widest_for(bitrate), room_since: None }
    }

    /// The widest picture to send at `bitrate`.
    fn update(&mut self, bitrate: u32, now: Instant) -> usize {
        // Growing takes half as much again, or it would flip back and forth around a step.
        let roomy = widest_for(bitrate / 3 * 2);
        if roomy <= self.current {
            self.room_since = None;
            self.current = self.current.min(widest_for(bitrate));
        } else if now - *self.room_since.get_or_insert(now) >= GROW_AFTER {
            self.room_since = None;
            self.current = roomy;
        }
        self.current
    }
}

pub struct VideoRequest {
    pub streams: Arc<StreamControl>,
    pub token: u64,
    pub stream_id: u32,
    pub monitor: MonitorRect,
    pub monitor_index: usize,
    pub quality: StreamQuality,
    /// The phone's WebSocket.
    pub tx: mpsc::Sender<Message>,
    /// The address the phone reached us at, and its own.
    pub local_ip: IpAddr,
    pub phone_ip: IpAddr,
    pub offer: String,
}

/// Video being sent. Dropping it stops everything.
pub struct VideoTask(tokio::task::JoinHandle<()>);

impl Drop for VideoTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub fn start(request: VideoRequest) -> VideoTask {
    VideoTask(tokio::spawn(async move {
        let result = run(&request).await;
        if !request.streams.is_active(request.token) {
            return;
        }
        let reason = result.err().map_or("the phone disconnected".to_string(), |e| e.to_string());
        println!("[Video] Stream {}: {reason}", request.stream_id);
        let msg = json!({ "type": "video_failed", "stream_id": request.stream_id });
        let _ = request.tx.send(Message::Text(msg.to_string().into())).await;
    }))
}

/// What the network side tells the encoder.
struct Wishes {
    bitrate: AtomicU32,
    keyframe: AtomicBool,
}

struct Frame {
    data: Vec<u8>,
    /// When the picture was captured, on the clock and since the stream started.
    captured: Instant,
    at: Duration,
}

fn configure(max_bitrate: u32) -> RtcConfig {
    let mut config = RtcConfig::new()
        .clear_codecs()
        .enable_h264(true)
        .enable_bwe(Some(Bitrate::from(u64::from(FIRST_BITRATE.min(max_bitrate)))))
        .set_extension(5, Extension::PlayoutDelay)
        .set_extension(8, Extension::ColorSpace);
    // iPhones offer "constrained high", which isn't in the default list.
    config.codec_config().add_h264(100.into(), Some(101.into()), true, 0x64_0c_1f);
    config
}

async fn run(request: &VideoRequest) -> Result<(), BoxError> {
    let (_, _, max_bitrate) = limits(request.quality);
    let mut rtc = configure(max_bitrate).build(Instant::now());
    let socket = UdpSocket::bind(SocketAddr::new(request.local_ip, 0)).await?;
    let local = socket.local_addr()?;
    rtc.add_local_candidate(Candidate::host(local, "udp")?);
    let offer = sdp::reveal_phone(&request.offer, request.phone_ip);
    let answer = rtc.sdp_api().accept_offer(str0m::change::SdpOffer::from_sdp_string(&offer)?)?;
    rtc.bwe().set_bitrate(Bitrate::from(u64::from(MIN_BITRATE)), Bitrate::from(u64::from(max_bitrate)));

    let msg = json!({
        "type": "video_answer",
        "stream_id": request.stream_id,
        "sdp": answer.to_sdp_string(),
    });
    request.tx.send(Message::Text(msg.to_string().into())).await?;

    let wishes = Arc::new(Wishes {
        bitrate: AtomicU32::new(FIRST_BITRATE.min(max_bitrate)),
        keyframe: AtomicBool::new(true),
    });
    // One picture waits at most: if the network falls behind, capturing waits too.
    let (frames_tx, mut frames) = mpsc::channel::<Frame>(1);
    let mut frames_tx = Some(frames_tx);
    let mut connected = false;
    let mut track: Option<Mid> = None;
    // Set once connected: the track and payload type to send with.
    let mut sending: Option<(Mid, Pt)> = None;
    let started = Instant::now();
    let mut buffer = vec![0u8; 2000];
    let timer = PreciseTimer::new()?;
    // Bytes handed over for sending that haven't left yet, roughly.
    let mut backlog = 0usize;

    loop {
        let timeout = loop {
            match rtc.poll_output()? {
                Output::Timeout(at) => break at,
                Output::Transmit(packet) => {
                    backlog = backlog.saturating_sub(packet.contents.len());
                    // A packet that can't be sent is a lost packet; those are dealt with.
                    let _ = socket.send_to(&packet.contents, packet.destination).await;
                }
                Output::Event(event) => match event {
                    Event::MediaAdded(media) if media.direction != Direction::Inactive => {
                        track.get_or_insert(media.mid);
                    }
                    Event::Connected => connected = true,
                    Event::KeyframeRequest(_) => wishes.keyframe.store(true, Ordering::Relaxed),
                    Event::EgressBitrateEstimate(
                        BweKind::Twcc { estimate, .. } | BweKind::Remb { estimate, .. },
                    ) => {
                        // Leave a tenth for retransmissions and packet headers.
                        let usable = (estimate.as_f64() * 0.9) as u32;
                        wishes.bitrate.store(usable.clamp(MIN_BITRATE, max_bitrate), Ordering::Relaxed);
                    }
                    Event::IceConnectionStateChange(IceConnectionState::Disconnected) | Event::Closed => {
                        return Ok(());
                    }
                    _ => {}
                },
            }
        };
        if !rtc.is_alive() {
            return Ok(());
        }
        // The connection and the track are reported in either order.
        if let (None, true, Some(mid)) = (sending, connected, track) {
            let (pt, profile) = choose_codec(&mut rtc, mid).ok_or("the phone can't play H.264")?;
            sending = Some((mid, pt));
            if let Some(tx) = frames_tx.take() {
                spawn_encoder(request, profile, Arc::clone(&wishes), tx)?;
            }
        }
        if sending.is_none() && started.elapsed() > CONNECT_PATIENCE {
            return Err("could not reach the phone over UDP".into());
        }

        let bytes_per_second = wishes.bitrate.load(Ordering::Relaxed) as usize / 8;
        let keeping_up = backlog <= bytes_per_second * MAX_BACKLOG.as_millis() as usize / 1000;
        if timeout <= Instant::now() {
            rtc.handle_input(Input::Timeout(Instant::now()))?;
            continue;
        }
        tokio::select! {
            received = socket.recv_from(&mut buffer) => {
                // Windows reports an earlier packet nobody was listening for as an error here.
                let Ok((length, source)) = received else { continue };
                let Ok(contents) = buffer[..length].try_into() else { continue };
                let packet = Receive { proto: Protocol::Udp, source, destination: local, contents };
                let input = Input::Receive(Instant::now(), packet);
                if rtc.accepts(&input) {
                    rtc.handle_input(input)?;
                }
            }
            frame = frames.recv(), if sending.is_some() && keeping_up => {
                // The encoder thread is gone: it failed, or the monitor changed.
                let frame = frame.ok_or("capturing stopped")?;
                backlog += frame.data.len();
                if let Some((mid, pt)) = sending {
                    send_frame(&mut rtc, mid, pt, frame)?;
                }
            }
            () = timer.wait_until(timeout) => {
                rtc.handle_input(Input::Timeout(Instant::now()))?;
            }
        }
    }
}

fn send_frame(rtc: &mut Rtc, mid: Mid, pt: Pt, frame: Frame) -> Result<(), BoxError> {
    // BT.709 colours at video levels with the sRGB curve, which is what a desktop uses.
    let colors = VideoColorSpace { primaries: 1, transfer: 13, matrix: 1, range: 1, ..Default::default() };
    let writer = rtc.writer(mid).ok_or("the video track is gone")?;
    let ticks = frame.at.as_micros() as u64 * 9 / 100;
    writer
        // Show each picture as soon as it arrives instead of smoothing over network jitter.
        .playout_delay(MediaTime::ZERO, MediaTime::ZERO)
        .color_space(colors)
        .write(pt, frame.captured, MediaTime::from_90khz(ticks), frame.data)?;
    Ok(())
}

/// High profile if the phone can play it, otherwise the one every phone can.
fn choose_codec(rtc: &mut Rtc, mid: Mid) -> Option<(Pt, Profile)> {
    let writer = rtc.writer(mid)?;
    let mut usable: Vec<(Profile, Pt)> = writer
        .payload_params()
        .filter(|p| p.spec().codec == Codec::H264 && p.spec().format.packetization_mode == Some(1))
        .filter_map(|p| match p.spec().format.profile_level_id.unwrap_or(0) >> 16 {
            0x64 => Some((Profile::High, p.pt())),
            0x42 => Some((Profile::Baseline, p.pt())),
            _ => None,
        })
        .collect();
    usable.sort_by_key(|(profile, _)| *profile != Profile::High);
    usable.first().map(|&(profile, pt)| (pt, profile))
}

/// Everything the capture thread needs.
struct Plan {
    streams: Arc<StreamControl>,
    token: u64,
    stream_id: u32,
    monitor: MonitorRect,
    monitor_index: usize,
    quality: StreamQuality,
    profile: Profile,
    wishes: Arc<Wishes>,
    phone: mpsc::Sender<Message>,
}

fn spawn_encoder(
    request: &VideoRequest,
    profile: Profile,
    wishes: Arc<Wishes>,
    frames: mpsc::Sender<Frame>,
) -> std::io::Result<()> {
    let plan = Plan {
        streams: Arc::clone(&request.streams),
        token: request.token,
        stream_id: request.stream_id,
        monitor: request.monitor,
        monitor_index: request.monitor_index,
        quality: request.quality,
        profile,
        wishes,
        phone: request.tx.clone(),
    };
    std::thread::Builder::new().name("screen-video".into()).spawn(move || {
        if let Err(e) = encode_screen(&plan, &frames) {
            eprintln!("[Video] Stream {}: {e}", plan.stream_id);
        }
    })?;
    Ok(())
}

impl Plan {
    fn tell_phone(&self, msg: serde_json::Value) {
        let _ = self.phone.blocking_send(Message::Text(msg.to_string().into()));
    }
}

/// Capture and encode until the stream stops or `frames` is closed.
fn encode_screen(plan: &Plan, frames: &mpsc::Sender<Frame>) -> windows::core::Result<()> {
    let (max_width, fps, _) = limits(plan.quality);
    let size = |limit: usize| {
        let (width, height) = (plan.monitor.width as usize, plan.monitor.height as usize);
        video_size(width, height, max_width.min(limit))
    };
    let open = |(width, height): (usize, usize), bitrate: u32| {
        let encoder = Encoder::new(Settings { width, height, fps, bitrate, profile: plan.profile })?;
        println!(
            "[Video] Stream {}: {width}x{height}, {} ({:?})",
            plan.stream_id, encoder.name, plan.profile
        );
        windows::core::Result::Ok((encoder, Nv12::new(width, height)))
    };
    let _mf = MediaFoundation::start()?;
    let mut bitrate = plan.wishes.bitrate.load(Ordering::Relaxed);
    let mut limit = WidthLimit::new(bitrate);
    let (mut encoder, mut picture) = open(size(limit.current), bitrate)?;
    let mut source = ScreenSource::new(plan.monitor, plan.monitor_index);

    // A little under one frame, so that the monitor's own rhythm sets the pace.
    let spacing = Duration::from_secs(1) * 8 / (fps * 10);
    let started = Instant::now();
    let mut last_start = started.checked_sub(spacing).unwrap_or(started);
    let mut seen = false;
    let mut blocked = false;
    let mut polish = 0;
    while plan.streams.is_active(plan.token) && !frames.is_closed() {
        std::thread::sleep(spacing.saturating_sub(last_start.elapsed()));
        last_start = Instant::now();
        let wait = if polish > 0 { Duration::from_secs(1) / fps } else { IDLE_WAIT };
        let grab = source.grab(wait, &mut picture);
        match grab {
            Grab::New => {
                seen = true;
                polish = POLISH_FRAMES;
            }
            Grab::Unchanged => {}
            Grab::Gone => {
                plan.tell_phone(json!({ "type": "stream_ended", "stream_id": plan.stream_id }));
                return Ok(());
            }
            Grab::Blocked => {}
        }
        // While access is being regained nothing is known, so only a new picture ends it.
        if (grab == Grab::Blocked && !blocked) || (grab == Grab::New && blocked) {
            blocked = !blocked;
            plan.tell_phone(json!({
                "type": "screen_blocked", "stream_id": plan.stream_id, "blocked": blocked,
            }));
        }
        let wanted = plan.wishes.bitrate.load(Ordering::Relaxed);
        let fitting = size(limit.update(wanted, Instant::now()));
        // A still picture may get bigger, but not smaller: the phone already has it.
        let still = grab != Grab::New && polish == 0;
        if fitting != (picture.width, picture.height) && (!still || fitting.0 > picture.width) {
            bitrate = wanted;
            (encoder, picture) = open(fitting, bitrate)?;
            seen = source.redraw(&mut picture);
            polish = POLISH_FRAMES;
        }

        let keyframe = seen && plan.wishes.keyframe.swap(false, Ordering::Relaxed);
        if grab != Grab::New && !keyframe && (polish == 0 || !seen) {
            continue;
        }
        polish = polish.saturating_sub(1);

        // The estimate moves constantly; only follow changes that matter.
        if wanted.abs_diff(bitrate) > bitrate / 10 {
            bitrate = wanted;
            encoder.set_bitrate(bitrate);
        }
        let captured = Instant::now();
        let at = captured - started;
        for data in encoder.encode(&picture, at, keyframe)? {
            if frames.blocking_send(Frame { data, captured, at }).is_err() {
                return Ok(());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
