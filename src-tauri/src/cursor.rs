//! The PC's real mouse pointer. Screen captures leave it out, so it is sent separately from the
//! frames: its position as soon as it moves (even while the picture is unchanged), and its image
//! whenever the shape changes (arrow, text beam, resize...).

use crate::input_handler::MonitorRect;
use crate::screen_stream::StreamControl;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// First byte of a binary pointer-image message (screen frames use `FRAME_KIND_JPEG`).
pub const FRAME_KIND_CURSOR: u8 = 2;
const POLL_INTERVAL: Duration = Duration::from_millis(8);

#[derive(Debug, Clone, PartialEq)]
pub struct CursorShape {
    pub width: u16,
    pub height: u16,
    /// The pixel of the image that points at things (the arrow's tip).
    pub hotspot: (u16, u16),
    /// Straight (not premultiplied) RGBA, top row first.
    pub rgba: Vec<u8>,
}

/// Where the pointer is on the virtual desktop. `shape` is None while it's hidden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorState {
    pub x: i32,
    pub y: i32,
    pub shape: Option<u32>,
}

/// Where pointer data comes from: Windows in the app, a script in tests.
pub trait CursorSource {
    fn state(&mut self) -> Option<CursorState>;
    fn shape(&mut self, id: u32) -> Option<CursorShape>;
}

/// Binary pointer image: [kind: u8][shape id: u32][width, height, hotspot x, hotspot y: u16]
/// [RGBA], all big-endian.
pub fn shape_message(id: u32, shape: &CursorShape) -> Vec<u8> {
    let mut msg = Vec::with_capacity(13 + shape.rgba.len());
    msg.push(FRAME_KIND_CURSOR);
    msg.extend_from_slice(&id.to_be_bytes());
    for v in [shape.width, shape.height, shape.hotspot.0, shape.hotspot.1] {
        msg.extend_from_slice(&v.to_be_bytes());
    }
    msg.extend_from_slice(&shape.rgba);
    msg
}

/// Position within the streamed monitor. The pointer counts as hidden while it's on another one.
fn position_message(state: CursorState, monitor: MonitorRect) -> String {
    let (x, y) = (state.x - monitor.x, state.y - monitor.y);
    let on_monitor =
        x >= 0 && y >= 0 && x < monitor.width as i32 && y < monitor.height as i32;
    json!({
        "type": "cursor",
        "x": x,
        "y": y,
        "visible": on_monitor && state.shape.is_some(),
        "shape": state.shape.unwrap_or(0),
    })
    .to_string()
}

pub struct CursorTracker {
    pub streams: Arc<StreamControl>,
    pub token: u64,
    pub tx: mpsc::Sender<Message>,
    pub monitor: MonitorRect,
}

/// Follow the pointer on its own thread until the stream stops.
pub fn spawn_tracker(tracker: CursorTracker) {
    #[cfg(target_os = "windows")]
    {
        let spawned = std::thread::Builder::new()
            .name("cursor-tracker".into())
            .spawn(move || track(&mut win::SystemCursor, &tracker));
        if let Err(e) = spawned {
            eprintln!("[Cursor] Could not start tracker thread: {}", e);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = tracker;
}

/// Send the pointer's position and image each time they change.
pub fn track(source: &mut impl CursorSource, t: &CursorTracker) {
    let mut sent: Option<CursorState> = None;
    let mut sent_shapes: Vec<u32> = Vec::new();
    while t.streams.is_active(t.token) {
        if let Some(state) = source.state().filter(|s| sent != Some(*s)) {
            if let Some(id) = state.shape.filter(|id| !sent_shapes.contains(id)) {
                if let Some(shape) = source.shape(id) {
                    // Must arrive (unlike positions): the phone keeps shapes by id.
                    if t.tx.blocking_send(Message::Binary(shape_message(id, &shape).into())).is_err() {
                        return;
                    }
                }
                sent_shapes.push(id);
            }
            match t.tx.try_send(Message::Text(position_message(state, t.monitor).into())) {
                Ok(()) => sent = Some(state),
                // Queue full: skip this position, a newer one follows.
                Err(mpsc::error::TrySendError::Full(_)) => {}
                Err(mpsc::error::TrySendError::Closed(_)) => return,
            }
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Combine a colour cursor's pixels (BGRA) with its mask (BGRA; black = opaque). Old cursors have
/// no alpha channel at all, so the mask decides what is see-through.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn color_to_rgba(color: &[u8], mask: &[u8]) -> Vec<u8> {
    let has_alpha = color.chunks_exact(4).any(|p| p[3] != 0);
    color
        .chunks_exact(4)
        .zip(mask.chunks_exact(4))
        .flat_map(|(c, m)| {
            let alpha = if has_alpha {
                c[3]
            } else if m[0] == 0 {
                255
            } else {
                0
            };
            [c[2], c[1], c[0], alpha]
        })
        .collect()
}

/// Turn a black-and-white cursor (AND mask stacked on XOR mask) into RGBA. Pixels that invert
/// what's behind them (the text beam) can't be expressed in RGBA, so they become black with a
/// white outline, which shows up on any background.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn mono_to_rgba(and_mask: &[u8], xor_mask: &[u8], width: usize) -> Vec<u8> {
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    let and: Vec<bool> = and_mask.chunks_exact(4).map(|p| p[0] != 0).collect();
    let xor: Vec<bool> = xor_mask.chunks_exact(4).map(|p| p[0] != 0).collect();
    let height = and.len() / width.max(1);
    let inverts = |x: i32, y: i32| {
        x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height && {
            let i = y as usize * width + x as usize;
            and[i] && xor[i]
        }
    };
    let mut rgba = Vec::with_capacity(and.len() * 4);
    for i in 0..width * height {
        let (x, y) = ((i % width) as i32, (i / width) as i32);
        rgba.extend_from_slice(&match (and[i], xor[i]) {
            (false, false) => BLACK,
            (false, true) => WHITE,
            (true, true) => BLACK,
            (true, false) => {
                let outlined = (-1..=1).any(|dy| (-1..=1).any(|dx| inverts(x + dx, y + dy)));
                if outlined { WHITE } else { [0; 4] }
            }
        });
    }
    rgba
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, HICON, ICONINFO,
    };

    pub struct SystemCursor;

    impl CursorSource for SystemCursor {
        fn state(&mut self) -> Option<CursorState> {
            let mut info = CURSORINFO {
                cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            // Fails while a UAC prompt or the lock screen owns the desktop.
            unsafe { GetCursorInfo(&mut info) }.ok()?;
            let visible = info.flags == CURSOR_SHOWING && !info.hCursor.is_invalid();
            Some(CursorState {
                x: info.ptScreenPos.x,
                y: info.ptScreenPos.y,
                // Windows handles only use their low 32 bits.
                shape: visible.then_some(info.hCursor.0 as usize as u32),
            })
        }

        fn shape(&mut self, id: u32) -> Option<CursorShape> {
            // Handles are sign-extended when widened to 64 bits.
            let handle = HICON(id as i32 as isize as *mut _);
            let mut info = ICONINFO::default();
            unsafe { GetIconInfo(handle, &mut info) }.ok()?;
            let shape = read_shape(&info);
            unsafe {
                // GetIconInfo hands out copies that we own.
                let _ = DeleteObject(info.hbmMask.into());
                if !info.hbmColor.is_invalid() {
                    let _ = DeleteObject(info.hbmColor.into());
                }
            }
            shape
        }
    }

    fn read_shape(info: &ICONINFO) -> Option<CursorShape> {
        let (width, mask_height, mask) = read_bitmap(info.hbmMask)?;
        let (height, rgba) = if info.hbmColor.is_invalid() {
            let half = mask.len() / 2;
            (mask_height / 2, mono_to_rgba(&mask[..half], &mask[half..], width))
        } else {
            let (_, height, color) = read_bitmap(info.hbmColor)?;
            (height, color_to_rgba(&color, &mask))
        };
        Some(CursorShape {
            width: width as u16,
            height: height as u16,
            hotspot: (info.xHotspot as u16, info.yHotspot as u16),
            rgba,
        })
    }

    /// Width, height and top-down BGRA pixels of a GDI bitmap.
    fn read_bitmap(bitmap: HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
        unsafe {
            let mut bm = BITMAP::default();
            let size = std::mem::size_of::<BITMAP>() as i32;
            if GetObjectW(bitmap.into(), size, Some(&mut bm as *mut _ as *mut _)) == 0 {
                return None;
            }
            let (width, height) = (bm.bmWidth as usize, bm.bmHeight as usize);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: bm.bmWidth,
                    biHeight: -bm.bmHeight, // negative = top row first
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = vec![0u8; width * height * 4];
            let dc = GetDC(None);
            let lines = GetDIBits(
                dc,
                bitmap,
                0,
                height as u32,
                Some(pixels.as_mut_ptr() as *mut _),
                &mut info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(None, dc);
            (lines != 0).then_some((width, height, pixels))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::UI::WindowsAndMessaging::{LoadCursorW, IDC_ARROW, IDC_IBEAM};

        #[test]
        fn system_cursors_are_read_with_visible_pixels() {
            for name in [IDC_ARROW, IDC_IBEAM] {
                let handle = unsafe { LoadCursorW(None, name) }.unwrap();
                let shape = SystemCursor.shape(handle.0 as usize as u32).expect("shape");
                let (w, h) = (shape.width as usize, shape.height as usize);
                assert!(w >= 16 && h >= 16, "{w}x{h}");
                assert_eq!(shape.rgba.len(), w * h * 4);
                assert!(shape.hotspot.0 < shape.width && shape.hotspot.1 < shape.height);
                let opaque = shape.rgba.chunks_exact(4).filter(|p| p[3] > 128).count();
                assert!(opaque > 10 && opaque < w * h, "{opaque} opaque pixels");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: MonitorRect = MonitorRect { x: 1920, y: -200, width: 2560, height: 1440 };
    const OFF: [u8; 4] = [0, 0, 0, 0];
    const ON: [u8; 4] = [255, 255, 255, 0];

    fn json_of(state: CursorState) -> serde_json::Value {
        serde_json::from_str(&position_message(state, MONITOR)).unwrap()
    }

    #[test]
    fn positions_are_relative_to_the_streamed_monitor() {
        let msg = json_of(CursorState { x: 2020, y: -150, shape: Some(7) });
        assert_eq!((msg["x"].as_i64(), msg["y"].as_i64()), (Some(100), Some(50)));
        assert_eq!(msg["visible"], true);
        assert_eq!(msg["shape"], 7);
    }

    #[test]
    fn a_pointer_on_another_monitor_or_hidden_is_not_visible() {
        assert_eq!(json_of(CursorState { x: 100, y: 100, shape: Some(7) })["visible"], false);
        assert_eq!(json_of(CursorState { x: 2020, y: 0, shape: None })["visible"], false);
    }

    #[test]
    fn shape_message_layout() {
        let shape = CursorShape { width: 1, height: 1, hotspot: (3, 4), rgba: vec![9, 8, 7, 6] };
        assert_eq!(
            shape_message(0x0102_0304, &shape),
            vec![FRAME_KIND_CURSOR, 1, 2, 3, 4, 0, 1, 0, 1, 0, 3, 0, 4, 9, 8, 7, 6]
        );
    }

    #[test]
    fn colour_cursors_keep_their_alpha_and_become_rgba() {
        assert_eq!(color_to_rgba(&[1, 2, 3, 128], &ON), vec![3, 2, 1, 128]);
    }

    #[test]
    fn colour_cursors_without_alpha_use_the_mask() {
        let color = [1, 2, 3, 0, 4, 5, 6, 0];
        let mask = [OFF, ON].concat();
        assert_eq!(color_to_rgba(&color, &mask), vec![3, 2, 1, 255, 6, 5, 4, 0]);
    }

    #[test]
    fn mono_cursors_map_black_white_and_transparent() {
        // Three pixels far enough from any inverting pixel to stay unoutlined.
        let and = [OFF, OFF, ON].concat();
        let xor = [OFF, ON, OFF].concat();
        assert_eq!(
            mono_to_rgba(&and, &xor, 3),
            vec![0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0]
        );
    }

    #[test]
    fn inverting_pixels_become_black_with_a_white_outline() {
        let and = [ON, ON, ON, ON].concat();
        let xor = [ON, OFF, OFF, OFF].concat();
        assert_eq!(
            mono_to_rgba(&and, &xor, 4),
            vec![0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    /// Plays back a list of states, then stops the stream.
    struct Script {
        states: Vec<CursorState>,
        next: usize,
        streams: Arc<StreamControl>,
    }

    impl CursorSource for Script {
        fn state(&mut self) -> Option<CursorState> {
            let state = self.states.get(self.next).copied();
            self.next += 1;
            if state.is_none() {
                self.streams.stop();
            }
            state
        }
        fn shape(&mut self, _id: u32) -> Option<CursorShape> {
            Some(CursorShape { width: 1, height: 1, hotspot: (0, 0), rgba: vec![0; 4] })
        }
    }

    /// What the phone receives: "shape 7" for an image, "x,y" for a position.
    fn play(states: Vec<CursorState>) -> Vec<String> {
        let streams = Arc::new(StreamControl::default());
        let token = streams.start();
        let (tx, mut rx) = mpsc::channel(100);
        let mut script = Script { states, next: 0, streams: Arc::clone(&streams) };
        track(&mut script, &CursorTracker { streams, token, tx, monitor: MONITOR });
        let mut out = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            out.push(match msg {
                Message::Binary(b) => format!("shape {}", b[4]),
                Message::Text(t) => {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                    format!("{},{}", v["x"], v["y"])
                }
                other => format!("{other:?}"),
            });
        }
        out
    }

    #[test]
    fn sends_changes_only_and_each_shape_once_before_it_is_used() {
        let at = |x: i32, shape: u32| CursorState { x: 1920 + x, y: -200, shape: Some(shape) };
        assert_eq!(
            play(vec![at(1, 7), at(1, 7), at(2, 7), at(2, 8), at(3, 7)]),
            ["shape 7", "1,0", "2,0", "shape 8", "2,0", "3,0"]
        );
    }
}
