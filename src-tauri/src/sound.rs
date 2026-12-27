//! The PC's sound on the phone: whatever the PC is playing is copied from its default output and
//! sent as plain samples. That is about 1.5 Mbit/s, little on Wi-Fi, and needs no decoder on the
//! phone. Nothing is sent while the PC is silent.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use windows::core::{Result, PWSTR};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

/// First byte of a binary sound message: [kind: u8][samples: i16 little-endian, left and right
/// alternating, 48000 of each per second].
pub const FRAME_KIND_SOUND: u8 = 3;
const RATE: u32 = 48_000;
const FRAME_BYTES: usize = 4;
/// How often to collect what was played.
const POLL: Duration = Duration::from_millis(5);
/// How often to check whether sound now goes to another device (headphones plugged in).
const DEVICE_CHECK: Duration = Duration::from_secs(1);
/// Sound that can't be sent in time is worthless, so it's dropped when this many messages wait.
const MAX_WAITING: usize = 30;

/// Sound being sent. Dropping it stops it.
pub struct SoundTask(Arc<AtomicBool>);

impl Drop for SoundTask {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

pub fn start(tx: mpsc::Sender<Message>) -> SoundTask {
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let spawned = std::thread::Builder::new().name("pc-sound".into()).spawn(move || {
        if let Err(e) = run(&tx, &stopped) {
            eprintln!("[Sound] {e}");
        }
    });
    if let Err(e) = spawned {
        eprintln!("[Sound] Could not start: {e}");
    }
    SoundTask(stop)
}

fn run(tx: &mpsc::Sender<Message>, stop: &AtomicBool) -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = follow_default_device(tx, stop);
        CoUninitialize();
        result
    }
}

unsafe fn follow_default_device(tx: &mpsc::Sender<Message>, stop: &AtomicBool) -> Result<()> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let mut reported = false;
    while !stop.load(Ordering::SeqCst) && !tx.is_closed() {
        // Fails while there is no output at all, or when the device in use disappears.
        if let Err(e) = listen(&devices, tx, stop) {
            if !reported {
                eprintln!("[Sound] Interrupted ({e}); trying again");
                reported = true;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    Ok(())
}

/// Send what the current default device plays, until that changes.
unsafe fn listen(
    devices: &IMMDeviceEnumerator,
    tx: &mpsc::Sender<Message>,
    stop: &AtomicBool,
) -> Result<()> {
    let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let id = device_id(&device)?;
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * FRAME_BYTES as u32,
        nBlockAlign: FRAME_BYTES as u16,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // Windows converts from whatever the device uses.
    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let buffer_100ns = 2_000_000; // 0.2 s
    client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, buffer_100ns, 0, &format, None)?;
    let capture: IAudioCaptureClient = client.GetService()?;
    client.Start()?;

    let mut checked = Instant::now();
    while !stop.load(Ordering::SeqCst) && !tx.is_closed() {
        std::thread::sleep(POLL);
        let mut played = Vec::new();
        while capture.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 {
                played.extend_from_slice(std::slice::from_raw_parts(data, frames as usize * FRAME_BYTES));
            }
            capture.ReleaseBuffer(frames)?;
        }
        if let Some(message) = sound_message(&played) {
            if tx.max_capacity() - tx.capacity() < MAX_WAITING {
                let _ = tx.try_send(Message::Binary(message.into()));
            }
        }
        if checked.elapsed() > DEVICE_CHECK {
            checked = Instant::now();
            if device_id(&devices.GetDefaultAudioEndpoint(eRender, eConsole)?)? != id {
                break;
            }
        }
    }
    client.Stop()
}

unsafe fn device_id(device: &IMMDevice) -> Result<String> {
    let id: PWSTR = device.GetId()?;
    let text = id.to_string().unwrap_or_default();
    CoTaskMemFree(Some(id.0 as *const _));
    Ok(text)
}

/// None if there is nothing to hear: some programs keep "playing" silence.
fn sound_message(samples: &[u8]) -> Option<Vec<u8>> {
    if samples.iter().all(|&b| b == 0) {
        return None;
    }
    let mut message = Vec::with_capacity(1 + samples.len());
    message.push(FRAME_KIND_SOUND);
    message.extend_from_slice(samples);
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_not_sent() {
        assert_eq!(sound_message(&[]), None);
        assert_eq!(sound_message(&[0; 400]), None);
        assert_eq!(sound_message(&[0, 0, 1, 0]), Some(vec![FRAME_KIND_SOUND, 0, 0, 1, 0]));
    }

    /// Opens this PC's real output, which must work whether or not anything is playing.
    #[test]
    #[ignore = "needs a sound device"]
    fn the_default_output_can_be_listened_to() {
        let (tx, mut rx) = mpsc::channel(100);
        let task = start(tx);
        let started = Instant::now();
        let mut bytes = 0;
        while started.elapsed() < Duration::from_secs(2) {
            match rx.try_recv() {
                Ok(Message::Binary(m)) => bytes += m.len() - 1,
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        println!("{:.2} s of sound in 2 s", bytes as f64 / f64::from(RATE) / FRAME_BYTES as f64);
        drop(task);
        std::thread::sleep(Duration::from_millis(200));
        assert!(rx.is_closed() || rx.try_recv().is_err());
    }
}
