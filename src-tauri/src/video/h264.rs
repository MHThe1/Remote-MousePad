//! H.264 through Media Foundation: the graphics card's encoder where there is one, otherwise the
//! software encoder that ships with Windows. One picture in, one out, with nothing held back.

use super::nv12::Nv12;
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result, GUID, PWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::Variant::VARIANT;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Profile {
    /// Every phone can play this.
    Baseline,
    /// Sharper for the same bandwidth; most phones can.
    High,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub width: usize,
    pub height: usize,
    pub fps: u32,
    pub bitrate: u32,
    pub profile: Profile,
}

/// One encoded picture in Annex B: NAL units, each after a start code.
type Picture = Vec<u8>;

/// How long the encoder may take over one picture before it counts as broken.
const PATIENCE: Duration = Duration::from_millis(1000);

/// Keeps Media Foundation running on this thread. Must outlive the encoder.
pub struct MediaFoundation(());

impl MediaFoundation {
    /// Fails where Windows comes without Media Foundation; the phone then keeps getting JPEGs.
    pub fn start() -> Result<Self> {
        unsafe {
            // It is linked to be loaded on first use (build.rs), and calling into a library that
            // isn't there would end the app.
            LoadLibraryW(w!("mfplat.dll"))?;
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(e);
            }
        }
        Ok(Self(()))
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub struct Encoder {
    transform: IMFTransform,
    controls: Option<ICodecAPI>,
    /// Hardware encoders announce what they want through events; the software one doesn't.
    events: Option<IMFMediaEventGenerator>,
    activate: IMFActivate,
    streams: (u32, u32),
    /// Pictures the hardware has said it is ready to take.
    wanted: u32,
    /// Parameter sets, for encoders that don't repeat them with each keyframe.
    headers: Vec<u8>,
    settings: Settings,
    pub name: String,
}

impl Encoder {
    pub fn new(settings: Settings) -> Result<Self> {
        let hardware = MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
        let software = MFT_ENUM_FLAG(MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
        let mut last = windows::core::Error::from_hresult(E_FAIL);
        for flags in [hardware, software] {
            for activate in list_encoders(flags)? {
                match Self::open(activate, settings) {
                    Ok(encoder) => return Ok(encoder),
                    Err(e) => last = e,
                }
            }
        }
        Err(last)
    }

    #[cfg(test)]
    fn software(settings: Settings) -> Result<Self> {
        let activate = list_encoders(MFT_ENUM_FLAG_SYNCMFT)?.into_iter().next();
        Self::open(activate.ok_or(windows::core::Error::from_hresult(E_FAIL))?, settings)
    }

    fn open(activate: IMFActivate, settings: Settings) -> Result<Self> {
        let name = friendly_name(&activate);
        let result = unsafe { Self::set_up(&activate, settings, name) };
        if result.is_err() {
            unsafe {
                let _ = activate.ShutdownObject();
            }
        }
        result
    }

    unsafe fn set_up(activate: &IMFActivate, s: Settings, name: String) -> Result<Self> {
        let transform: IMFTransform = activate.ActivateObject()?;
        let attributes = transform.GetAttributes().ok();
        let is_async = attributes.as_ref().is_some_and(|a| a.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0);
        if let Some(attributes) = &attributes {
            if is_async {
                attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            }
            let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
        }

        // Not every encoder numbers its streams; those that don't use 0 and 0.
        let (mut input, mut output) = ([0u32], [0u32]);
        let _ = transform.GetStreamIDs(&mut input, &mut output);
        let streams = (input[0], output[0]);

        let controls = transform.cast::<ICodecAPI>().ok();
        let encoder = Self {
            transform,
            controls,
            events: None,
            activate: activate.clone(),
            streams,
            wanted: 0,
            headers: Vec::new(),
            settings: s,
            name,
        };
        // Encoders differ in which of these they know; none is essential.
        encoder.set(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_CBR.0 as u32);
        encoder.set(&CODECAPI_AVEncCommonMeanBitRate, s.bitrate);
        encoder.set(&CODECAPI_AVLowLatencyMode, true);
        encoder.set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32);
        // Keyframes are big, so they are only sent when the phone needs one.
        encoder.set(&CODECAPI_AVEncMPVGOPSize, u32::MAX);
        if is_async {
            // Two pictures' worth: when the whole screen changes, a rough picture arrives soon and
            // the next few sharpen it, instead of one big one arriving late. Only for hardware;
            // the software encoder would leave the picture rough. Has no effect once running.
            encoder.set(&CODECAPI_AVEncCommonBufferSize, s.bitrate / s.fps * 2);
        }
        encoder.set_types()?;

        let mut encoder = encoder;
        if is_async {
            encoder.events = Some(encoder.transform.cast()?);
        }
        encoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        encoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        encoder.read_headers();
        Ok(encoder)
    }

    unsafe fn set_types(&self) -> Result<()> {
        let s = &self.settings;
        let common = |subtype: &GUID| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pair(s.width as u32, s.height as u32))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pair(s.fps, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            // See nv12.rs for the colours. The curve is sRGB, which is what a desktop uses.
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_sRGB.0 as u32)?;
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            Ok(t)
        };
        let output = common(&MFVideoFormat_H264)?;
        output.SetUINT32(&MF_MT_AVG_BITRATE, s.bitrate)?;
        let profile = match s.profile {
            Profile::Baseline => eAVEncH264VProfile_ConstrainedBase,
            Profile::High => eAVEncH264VProfile_High,
        };
        output.SetUINT32(&MF_MT_MPEG2_PROFILE, profile.0 as u32)?;
        if self.transform.SetOutputType(self.streams.1, &output, 0).is_err() {
            // Some only know plain Baseline, which they write without its unusual features.
            if s.profile == Profile::Baseline {
                output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            }
            self.transform.SetOutputType(self.streams.1, &output, 0)?;
        }
        self.transform.SetInputType(self.streams.0, &common(&MFVideoFormat_NV12)?, 0)
    }

    fn set(&self, key: &GUID, value: impl Into<VARIANT>) -> bool {
        let value = value.into();
        self.controls.as_ref().is_some_and(|c| unsafe { c.SetValue(key, &value).is_ok() })
    }

    pub fn set_bitrate(&mut self, bitrate: u32) {
        if self.settings.bitrate != bitrate {
            self.settings.bitrate = bitrate;
            self.set(&CODECAPI_AVEncCommonMeanBitRate, bitrate);
        }
    }

    /// Encode one picture. `at` must keep increasing. A picture can come out empty-handed at the
    /// very start with encoders that want a second one first.
    pub fn encode(&mut self, frame: &Nv12, at: Duration, keyframe: bool) -> Result<Vec<Picture>> {
        debug_assert_eq!((frame.width, frame.height), (self.settings.width, self.settings.height));
        if keyframe {
            self.set(&CODECAPI_AVEncVideoForceKeyFrame, 1u32);
        }
        unsafe {
            let sample = self.sample(frame, at)?;
            let mut pictures = Vec::new();
            if self.events.is_none() {
                self.transform.ProcessInput(self.streams.0, &sample, 0)?;
                while let Some(picture) = self.output()? {
                    pictures.push(picture);
                }
                return Ok(pictures);
            }

            let deadline = Instant::now() + PATIENCE;
            while self.wanted == 0 {
                self.next_event(deadline, &mut pictures)?;
            }
            self.wanted -= 1;
            self.transform.ProcessInput(self.streams.0, &sample, 0)?;
            // Wait for this picture instead of collecting it with the next: that would add a
            // whole frame of delay, or leave the last change unseen until something else moves.
            let deadline = Instant::now() + PATIENCE;
            while pictures.is_empty() {
                self.next_event(deadline, &mut pictures)?;
            }
            Ok(pictures)
        }
    }

    unsafe fn sample(&self, frame: &Nv12, at: Duration) -> Result<IMFSample> {
        let buffer = MFCreateMemoryBuffer(frame.data.len() as u32)?;
        let mut target = std::ptr::null_mut();
        buffer.Lock(&mut target, None, None)?;
        std::ptr::copy_nonoverlapping(frame.data.as_ptr(), target, frame.data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(frame.data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime((at.as_nanos() / 100) as i64)?;
        sample.SetSampleDuration(10_000_000 / i64::from(self.settings.fps))?;
        Ok(sample)
    }

    /// Handle one event from a hardware encoder, waiting for it until `deadline`.
    unsafe fn next_event(&mut self, deadline: Instant, pictures: &mut Vec<Picture>) -> Result<()> {
        let Some(events) = &self.events else { return Ok(()) };
        let event = loop {
            match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(event) => break event,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_micros(300));
                }
                Err(e) => return Err(e),
            }
        };
        event.GetStatus()?.ok()?;
        let kind = event.GetType()?;
        if kind == METransformNeedInput.0 as u32 {
            self.wanted += 1;
        } else if kind == METransformHaveOutput.0 as u32 {
            pictures.extend(self.output()?);
        }
        Ok(())
    }

    /// Take one finished picture, if there is one.
    unsafe fn output(&mut self) -> Result<Option<Picture>> {
        loop {
            let info = self.transform.GetOutputStreamInfo(self.streams.1)?;
            let provides = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
            let sample = if info.dwFlags & provides != 0 {
                None
            } else {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1 << 16))?)?;
                Some(sample)
            };
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: self.streams.1,
                pSample: ManuallyDrop::new(sample),
                ..Default::default()
            }];
            let mut status = 0;
            let result = self.transform.ProcessOutput(0, &mut buffers, &mut status);
            let [mut buffer] = buffers;
            let sample = ManuallyDrop::take(&mut buffer.pSample);
            drop(ManuallyDrop::take(&mut buffer.pEvents));
            match result {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let new = self.transform.GetOutputAvailableType(self.streams.1, 0)?;
                    self.transform.SetOutputType(self.streams.1, &new, 0)?;
                    self.read_headers();
                    if self.events.is_some() {
                        return Ok(None); // another event follows with the picture
                    }
                    continue;
                }
                Err(e) => return Err(e),
            }
            let Some(sample) = sample else { return Ok(None) };
            return self.picture(&sample).map(Some);
        }
    }

    unsafe fn picture(&mut self, sample: &IMFSample) -> Result<Picture> {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut start, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut start, None, Some(&mut length))?;
        let mut data = std::slice::from_raw_parts(start, length as usize).to_vec();
        buffer.Unlock()?;

        let kinds: Vec<u8> = nal_kinds(&data).collect();
        if kinds.contains(&NAL_KEYFRAME) && !kinds.contains(&NAL_SEQUENCE) {
            if self.headers.is_empty() {
                self.read_headers();
            }
            data.splice(0..0, self.headers.iter().copied());
        }
        Ok(data)
    }

    unsafe fn read_headers(&mut self) {
        let Ok(current) = self.transform.GetOutputCurrentType(self.streams.1) else { return };
        let Ok(size) = current.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) else { return };
        let mut headers = vec![0; size as usize];
        if current.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut headers, None).is_ok() {
            self.headers = headers;
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.activate.ShutdownObject();
        }
    }
}

fn pair(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

fn list_encoders(flags: MFT_ENUM_FLAG) -> Result<Vec<IMFActivate>> {
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    unsafe {
        let (mut list, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
        MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&output), &mut list, &mut count)?;
        if list.is_null() {
            return Ok(Vec::new());
        }
        let found = (0..count as usize).filter_map(|i| list.add(i).read()).collect();
        CoTaskMemFree(Some(list as *const _));
        Ok(found)
    }
}

fn friendly_name(activate: &IMFActivate) -> String {
    unsafe {
        let (mut text, mut length) = (PWSTR::null(), 0);
        if activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut text, &mut length).is_err() {
            return "unnamed encoder".into();
        }
        let name = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as *const _));
        name
    }
}

const NAL_KEYFRAME: u8 = 5;
const NAL_SEQUENCE: u8 = 7;

/// The type of each NAL unit in an Annex B stream.
fn nal_kinds(data: &[u8]) -> impl Iterator<Item = u8> + '_ {
    data.windows(4).filter(|w| w[..3] == [0, 0, 1]).map(|w| w[3] & 0x1f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: Settings =
        Settings { width: 640, height: 360, fps: 60, bitrate: 4_000_000, profile: Profile::High };

    /// None where Windows doesn't have it, like on some build servers.
    fn media_foundation() -> Option<MediaFoundation> {
        MediaFoundation::start().map_err(|e| println!("skipped: no Media Foundation ({e})")).ok()
    }

    /// A grey picture with a bright bar that moves with `step`.
    fn picture(step: usize, s: &Settings) -> Nv12 {
        let mut frame = Nv12::new(s.width, s.height);
        frame.data.fill(128);
        for y in 0..s.height {
            let from = y * s.width + (step * 8) % (s.width - 40);
            frame.data[from..from + 40].fill(220);
        }
        frame
    }

    /// Encodes 30 pictures, asking for a keyframe at number 20. Returns those that came out.
    fn run(encoder: &mut Encoder) -> Vec<Picture> {
        let s = encoder.settings;
        let mut out = Vec::new();
        for i in 0..30 {
            let at = Duration::from_micros(16_667) * i as u32;
            out.extend(encoder.encode(&picture(i, &s), at, i == 20).unwrap());
        }
        out
    }

    fn check(pictures: &[Picture], name: &str) {
        assert_eq!(pictures.len(), 30, "{name}: one out for each one in");
        let is_keyframe = |p: &Picture| nal_kinds(p).any(|kind| kind == NAL_KEYFRAME);
        let keyframes: Vec<usize> = (0..30).filter(|&i| is_keyframe(&pictures[i])).collect();
        assert_eq!(keyframes, [0, 20], "{name}: keyframes only at the start and on request");
        for i in keyframes {
            let kinds: Vec<u8> = nal_kinds(&pictures[i]).collect();
            assert!(kinds.contains(&7) && kinds.contains(&8), "{name}: parameter sets, got {kinds:?}");
        }
    }

    #[test]
    fn the_best_encoder_here_gives_one_picture_for_each_one_it_gets() {
        let Some(_mf) = media_foundation() else { return };
        for profile in [Profile::High, Profile::Baseline] {
            let mut encoder = Encoder::new(Settings { profile, ..SETTINGS }).unwrap();
            println!("{} ({profile:?})", encoder.name);
            check(&run(&mut encoder), &encoder.name.clone());
        }
    }

    #[test]
    fn the_software_encoder_does_too() {
        let Some(_mf) = media_foundation() else { return };
        for profile in [Profile::High, Profile::Baseline] {
            let mut encoder = Encoder::software(Settings { profile, ..SETTINGS }).unwrap();
            println!("{} ({profile:?})", encoder.name);
            check(&run(&mut encoder), &encoder.name.clone());
        }
    }

    #[test]
    fn sizes_of_unusual_screens_work() {
        let Some(_mf) = media_foundation() else { return };
        for (width, height) in [(1366, 768), (960, 540), (1080, 1920), (2560, 1080), (3840, 2160)] {
            let settings = Settings { width, height, ..SETTINGS };
            for encoder in [Encoder::new(settings), Encoder::software(settings)] {
                let mut encoder = encoder.unwrap();
                let first = encoder.encode(&picture(0, &settings), Duration::ZERO, false).unwrap();
                assert_eq!(first.len(), 1, "{} at {width}x{height}", encoder.name);
            }
        }
    }

    #[test]
    fn nal_units_are_found_after_long_and_short_start_codes() {
        let data = [0, 0, 0, 1, 0x67, 9, 0, 0, 1, 0x68, 9, 9, 0, 0, 1, 0x65, 1];
        assert_eq!(nal_kinds(&data).collect::<Vec<_>>(), [7, 8, 5]);
    }
}
