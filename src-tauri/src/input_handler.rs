use enigo::{
    Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings,
};
use crate::screen_stream::StreamQuality;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RemoteCommand {
    MouseMove { dx: i32, dy: i32 },
    MouseClick { button: MouseButton },
    MouseDown { button: MouseButton },
    MouseUp { button: MouseButton },
    /// Wheel units: 120 = one notch. Positive `dy` scrolls down, positive `dx` scrolls right.
    Scroll { dx: i32, dy: i32 },
    KeyPress { key: String },
    /// Hold a key (e.g. a locked Alt for Alt+Tab) until the matching `KeyUp`.
    KeyDown { key: String },
    KeyUp { key: String },
    Text { text: String },
    Media { action: MediaAction },
    Power { action: PowerAction },
    GetWindows,
    GetMonitors,
    FocusWindow { id: u64 },
    SetClipboard { text: String },
    GetClipboard,
    /// Pixel coordinates within the monitor currently being streamed.
    MouseMoveAbs { x: i32, y: i32 },
    StartScreenStream {
        #[serde(default)]
        monitor_index: usize,
        #[serde(default)]
        quality: StreamQuality,
    },
    StopScreenStream,
    /// The phone has drawn a frame of stream `stream_id` and can take another.
    FrameAck { stream_id: u32 },
    /// The phone can play live video of stream `stream_id`; `sdp` is its WebRTC offer.
    VideoOffer { stream_id: u32, sdp: String },
    /// Play the PC's sound on the phone, or stop doing so.
    StartSound,
    StopSound,
    /// The phone wants to send files with these names (see files.rs).
    SendFiles { names: Vec<String> },
    /// It has sent the files these tickets were for.
    FilesSent { tickets: Vec<String> },
    /// The phone wants the files copied on the PC.
    GetCopiedFiles,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum MediaAction {
    PlayPause,
    Next,
    Prev,
    VolUp,
    VolDown,
    Mute,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Sleep,
    Lock,
    Restart,
    Shutdown,
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// One notch of a physical mouse wheel, in Windows wheel units.
pub const WHEEL_NOTCH: i32 = 120;

pub struct InputHandler {
    enigo: Enigo,
    held: HeldInputs,
    #[cfg(not(target_os = "windows"))]
    wheel: (WheelAccumulator, WheelAccumulator),
}

impl InputHandler {
    pub fn new() -> Result<Self, BoxError> {
        let enigo = Enigo::new(&Settings::default())?;
        Ok(Self {
            enigo,
            held: HeldInputs::default(),
            #[cfg(not(target_os = "windows"))]
            wheel: Default::default(),
        })
    }

    pub fn handle(&mut self, cmd: RemoteCommand) -> Result<(), BoxError> {
        match cmd {
            RemoteCommand::MouseMove { dx, dy } => {
                self.enigo.move_mouse(dx, dy, Coordinate::Rel)?;
            }
            RemoteCommand::MouseClick { button } => {
                let btn = map_button(&button);
                self.enigo.button(btn, Direction::Click)?;
            }
            RemoteCommand::MouseDown { button } => {
                let btn = map_button(&button);
                self.enigo.button(btn, Direction::Press)?;
                self.held.press_button(btn);
            }
            RemoteCommand::MouseUp { button } => {
                let btn = map_button(&button);
                self.held.release_button(btn);
                self.enigo.button(btn, Direction::Release)?;
            }
            RemoteCommand::Scroll { dx, dy } => {
                self.scroll(dx, dy)?;
            }
            RemoteCommand::KeyPress { ref key } => {
                self.key_press(key)?;
            }
            RemoteCommand::KeyDown { ref key } => {
                if let Some(k) = str_to_key(key) {
                    if !self.held.is_key_held(k) {
                        self.enigo.key(k, Direction::Press)?;
                        self.held.press_key(k);
                    }
                }
            }
            RemoteCommand::KeyUp { ref key } => {
                if let Some(k) = str_to_key(key) {
                    self.held.release_key(k);
                    self.enigo.key(k, Direction::Release)?;
                }
            }
            RemoteCommand::Text { ref text } => {
                self.enigo.text(text)?;
            }
            RemoteCommand::Media { ref action } => {
                handle_media(&mut self.enigo, action)?;
            }
            RemoteCommand::Power { ref action } => {
                handle_power(action)?;
            }
            RemoteCommand::GetWindows
            | RemoteCommand::GetMonitors
            | RemoteCommand::FocusWindow { .. }
            | RemoteCommand::SetClipboard { .. }
            | RemoteCommand::GetClipboard
            | RemoteCommand::MouseMoveAbs { .. }
            | RemoteCommand::StartScreenStream { .. }
            | RemoteCommand::StopScreenStream
            | RemoteCommand::FrameAck { .. }
            | RemoteCommand::VideoOffer { .. }
            | RemoteCommand::StartSound
            | RemoteCommand::StopSound
            | RemoteCommand::SendFiles { .. }
            | RemoteCommand::FilesSent { .. }
            | RemoteCommand::GetCopiedFiles => {
                // handled in ws_server
            }
        }
        Ok(())
    }

    /// Move the cursor to virtual-desktop coordinates (physical pixels, any monitor).
    pub fn move_abs(&mut self, x: i32, y: i32) -> Result<(), BoxError> {
        // enigo scales absolute moves to the primary display only, so on Windows it can
        // never reach another monitor.
        #[cfg(target_os = "windows")]
        send_move_abs(x, y)?;
        #[cfg(not(target_os = "windows"))]
        self.enigo.move_mouse(x, y, Coordinate::Abs)?;
        Ok(())
    }

    /// Release every key and button this phone is still holding down.
    pub fn release_all(&mut self) {
        let (keys, buttons) = self.held.take_all();
        for button in buttons {
            let _ = self.enigo.button(button, Direction::Release);
        }
        for key in keys.into_iter().rev() {
            let _ = self.enigo.key(key, Direction::Release);
        }
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), BoxError> {
        #[cfg(target_os = "windows")]
        send_wheel(dx, dy)?;
        #[cfg(not(target_os = "windows"))]
        {
            let notches_y = self.wheel.1.add(dy);
            let notches_x = self.wheel.0.add(dx);
            if notches_y != 0 {
                self.enigo.scroll(notches_y, enigo::Axis::Vertical)?;
            }
            if notches_x != 0 {
                self.enigo.scroll(notches_x, enigo::Axis::Horizontal)?;
            }
        }
        Ok(())
    }

    fn key_press(&mut self, combo: &str) -> Result<(), BoxError> {
        // Run every step even if one fails, so pressed modifiers still get released.
        let mut first_error = None;
        for action in plan_key_press(combo, self.held.keys()) {
            let step = match action {
                KeyAction::Press(k) => self.enigo.key(k, Direction::Press),
                KeyAction::Release(k) => self.enigo.key(k, Direction::Release),
                KeyAction::Click(k) => self.enigo.key(k, Direction::Click),
                KeyAction::Text(t) => self.enigo.text(&t),
            };
            if let Err(e) = step {
                first_error.get_or_insert(e);
            }
        }
        match first_error {
            Some(e) => Err(e.into()),
            None => Ok(()),
        }
    }
}

impl Drop for InputHandler {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// One step of a key combo, in the order it must be sent to the OS.
#[derive(Debug, PartialEq)]
pub enum KeyAction {
    Press(Key),
    Release(Key),
    Click(Key),
    Text(String),
}

/// Plan the OS key events for a combo such as "ctrl+shift+escape", given the keys the phone is
/// already holding down (locked modifiers).
pub fn plan_key_press(combo: &str, held: &[Key]) -> Vec<KeyAction> {
    // "+" separates the keys, but can also be the last one: "ctrl++", or just "+".
    let (modifiers, main) = match combo.strip_suffix('+') {
        Some(rest) => (rest.strip_suffix('+').unwrap_or(rest), "+"),
        None => combo.rsplit_once('+').unwrap_or(("", combo)),
    };
    let Some(mut main_key) = str_to_key(main) else {
        return Vec::new();
    };

    let names = modifiers.split('+');
    let mut modifiers: Vec<Key> = Vec::new();
    for modifier in names.filter_map(str_to_modifier) {
        if !held.contains(&modifier) && !modifiers.contains(&modifier) {
            modifiers.push(modifier);
        }
    }

    // Unicode text input ignores modifiers, so only type as text when none are involved.
    let type_as_text =
        matches!(main_key, Key::Unicode(_)) && modifiers.is_empty() && held.is_empty();
    if let (Key::Unicode(c), false) = (main_key, type_as_text) {
        if let Some(key) = shifted_key(c) {
            main_key = key;
            if !held.contains(&Key::Shift) && !modifiers.contains(&Key::Shift) {
                modifiers.push(Key::Shift);
            }
        }
    }
    let mut actions: Vec<KeyAction> = modifiers.iter().map(|&k| KeyAction::Press(k)).collect();
    actions.push(if type_as_text {
        KeyAction::Text(main.to_string())
    } else {
        KeyAction::Click(main_key)
    });
    actions.extend(modifiers.iter().rev().map(|&k| KeyAction::Release(k)));
    actions
}

/// The key that types `c` together with Shift on the PC's keyboard layout ("+" and "?" on many),
/// or None if `c` doesn't take Shift. enigo can't press such characters by itself.
#[cfg(target_os = "windows")]
fn shifted_key(c: char) -> Option<Key> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, VkKeyScanExW};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let unit = u16::try_from(u32::from(c)).ok()?;
    let found = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        VkKeyScanExW(unit, GetKeyboardLayout(thread))
    };
    // High byte: the modifiers it takes (1 = Shift alone). Low byte: the key.
    (found >> 8 == 1).then_some(Key::Other((found & 0xff) as u32))
}

#[cfg(not(target_os = "windows"))]
fn shifted_key(_: char) -> Option<Key> {
    None
}

/// Keys and buttons currently held down on the PC on behalf of a phone, so they can all be
/// released if the phone disconnects mid-press.
#[derive(Default)]
pub struct HeldInputs {
    keys: Vec<Key>,
    buttons: Vec<Button>,
}

impl HeldInputs {
    pub fn press_key(&mut self, key: Key) {
        if !self.keys.contains(&key) {
            self.keys.push(key);
        }
    }
    pub fn release_key(&mut self, key: Key) {
        self.keys.retain(|k| *k != key);
    }
    pub fn is_key_held(&self, key: Key) -> bool {
        self.keys.contains(&key)
    }
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }
    pub fn press_button(&mut self, button: Button) {
        if !self.buttons.contains(&button) {
            self.buttons.push(button);
        }
    }
    pub fn release_button(&mut self, button: Button) {
        self.buttons.retain(|b| *b != button);
    }
    pub fn take_all(&mut self) -> (Vec<Key>, Vec<Button>) {
        (std::mem::take(&mut self.keys), std::mem::take(&mut self.buttons))
    }
}

/// A monitor's position and size on the virtual desktop, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Convert monitor-local pixel coordinates to virtual-desktop coordinates, clamped inside the
/// monitor. Without a known monitor the coordinates are used as-is (primary monitor).
pub fn monitor_to_virtual(x: i32, y: i32, rect: Option<MonitorRect>) -> (i32, i32) {
    let Some(r) = rect else {
        return (x, y);
    };
    let max_x = r.width.saturating_sub(1) as i32;
    let max_y = r.height.saturating_sub(1) as i32;
    (r.x + x.clamp(0, max_x), r.y + y.clamp(0, max_y))
}

/// Pixel -> the 0..65535 scale of an absolute `SendInput` move. Windows maps it back rounding
/// down, so this rounds up to land on exactly the same pixel.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn normalized_abs(pixel: i32, origin: i32, size: i32) -> i32 {
    let size = i64::from(size.max(1));
    let offset = (i64::from(pixel) - i64::from(origin)).clamp(0, size - 1);
    ((offset * 65536 + size - 1) / size) as i32
}

/// Move the pointer with `SendInput`, like button events, so that a press, move and release
/// happen in the order they were sent (`SetCursorPos` could overtake a queued button press and
/// start a drag in the wrong place).
#[cfg(target_os = "windows")]
fn send_move_abs(x: i32, y: i32) -> Result<(), BoxError> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    let input = unsafe {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: normalized_abs(x, GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN)),
                    dy: normalized_abs(y, GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)),
                    dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    ..Default::default()
                },
            },
        }
    };
    if unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) } != 1 {
        return Err("SendInput refused a mouse move".into());
    }
    Ok(())
}

/// Protocol: positive `dy` scrolls down. Windows: positive wheel delta scrolls up.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn vertical_wheel_delta(dy: i32) -> i32 {
    -dy
}

/// Send wheel input with sub-notch precision, so apps that support it scroll smoothly
/// instead of jumping 3 lines at a time.
#[cfg(target_os = "windows")]
fn send_wheel(dx: i32, dy: i32) -> Result<(), BoxError> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL,
        MOUSEINPUT, MOUSE_EVENT_FLAGS,
    };

    fn wheel_input(flags: MOUSE_EVENT_FLAGS, delta: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    // mouseData is a DWORD that carries a signed delta.
                    mouseData: delta as u32,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        }
    }

    let mut inputs = Vec::with_capacity(2);
    if dy != 0 {
        inputs.push(wheel_input(MOUSEEVENTF_WHEEL, vertical_wheel_delta(dy)));
    }
    if dx != 0 {
        inputs.push(wheel_input(MOUSEEVENTF_HWHEEL, dx));
    }
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(format!("SendInput sent {} of {} wheel events", sent, inputs.len()).into());
    }
    Ok(())
}

/// Turns sub-notch wheel units (120 = one notch) into whole notches for backends that can only
/// scroll by notches, carrying the remainder over to the next call.
#[cfg_attr(target_os = "windows", allow(dead_code))]
#[derive(Default)]
pub struct WheelAccumulator {
    rest: i32,
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
impl WheelAccumulator {
    pub fn add(&mut self, units: i32) -> i32 {
        self.rest += units;
        let notches = self.rest / WHEEL_NOTCH; // truncates toward zero
        self.rest -= notches * WHEEL_NOTCH;
        notches
    }
}

fn map_button(button: &MouseButton) -> Button {
    match button {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
    }
}

fn str_to_modifier(s: &str) -> Option<Key> {
    match s.to_lowercase().as_str() {
        "ctrl" | "control" => Some(Key::Control),
        "alt" => Some(Key::Alt),
        "shift" => Some(Key::Shift),
        "win" | "super" | "meta" => Some(Key::Meta),
        _ => None,
    }
}

fn str_to_key(s: &str) -> Option<Key> {
    match s.to_lowercase().as_str() {
        "enter" | "return" => Some(Key::Return),
        "backspace" => Some(Key::Backspace),
        "tab" => Some(Key::Tab),
        "escape" | "esc" => Some(Key::Escape),
        "space" | " " => Some(Key::Space),
        "delete" | "del" => Some(Key::Delete),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "pageup" => Some(Key::PageUp),
        "pagedown" => Some(Key::PageDown),
        "up" => Some(Key::UpArrow),
        "down" => Some(Key::DownArrow),
        "left" => Some(Key::LeftArrow),
        "right" => Some(Key::RightArrow),
        "f1" => Some(Key::F1),
        "f2" => Some(Key::F2),
        "f3" => Some(Key::F3),
        "f4" => Some(Key::F4),
        "f5" => Some(Key::F5),
        "f6" => Some(Key::F6),
        "f7" => Some(Key::F7),
        "f8" => Some(Key::F8),
        "f9" => Some(Key::F9),
        "f10" => Some(Key::F10),
        "f11" => Some(Key::F11),
        "f12" => Some(Key::F12),
        "ctrl" | "control" => Some(Key::Control),
        "alt" => Some(Key::Alt),
        "shift" => Some(Key::Shift),
        "win" | "super" | "meta" => Some(Key::Meta),
        "capslock" => Some(Key::CapsLock),
        "insert" => Some(Key::Insert),
        s if s.len() == 1 => {
            let c = s.chars().next()?;
            Some(Key::Unicode(c))
        }
        _ => None,
    }
}

fn handle_media(
    enigo: &mut Enigo,
    action: &MediaAction,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let key = match action {
        MediaAction::PlayPause => Key::MediaPlayPause,
        MediaAction::Next => Key::MediaNextTrack,
        MediaAction::Prev => Key::MediaPrevTrack,
        MediaAction::VolUp => Key::VolumeUp,
        MediaAction::VolDown => Key::VolumeDown,
        MediaAction::Mute => Key::VolumeMute,
    };
    enigo.key(key, Direction::Click)?;
    Ok(())
}

fn handle_power(action: &PowerAction) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(target_os = "windows")]
    {
        use std::process::Command;
        match action {
            PowerAction::Sleep => {
                Command::new("rundll32.exe")
                    .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                    .spawn()?;
            }
            PowerAction::Lock => {
                Command::new("rundll32.exe")
                    .args(["user32.dll,LockWorkStation"])
                    .spawn()?;
            }
            PowerAction::Restart => {
                Command::new("shutdown")
                    .args(["/r", "/t", "5"])
                    .spawn()?;
            }
            PowerAction::Shutdown => {
                Command::new("shutdown")
                    .args(["/s", "/t", "5"])
                    .spawn()?;
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::process::Command;
        match action {
            PowerAction::Sleep => { Command::new("pmset").args(["sleepnow"]).spawn()?; }
            PowerAction::Lock => { Command::new("pmset").args(["displaysleepnow"]).spawn()?; }
            PowerAction::Restart => { Command::new("shutdown").args(["-r", "now"]).spawn()?; }
            PowerAction::Shutdown => { Command::new("shutdown").args(["-h", "now"]).spawn()?; }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> RemoteCommand {
        serde_json::from_str(json).expect("valid command")
    }

    #[test]
    fn start_screen_stream_parses_with_and_without_monitor_index() {
        assert!(matches!(
            parse(r#"{"type":"start_screen_stream"}"#),
            RemoteCommand::StartScreenStream { monitor_index: 0, .. }
        ));
        // Whitespace after the colon used to defeat the old substring match.
        assert!(matches!(
            parse(r#"{"type": "start_screen_stream", "monitor_index": 2}"#),
            RemoteCommand::StartScreenStream { monitor_index: 2, .. }
        ));
        assert!(matches!(
            parse(r#"{"type":"stop_screen_stream"}"#),
            RemoteCommand::StopScreenStream
        ));
    }

    #[test]
    fn start_screen_stream_carries_the_quality_and_defaults_to_balanced() {
        use crate::screen_stream::StreamQuality;
        assert!(matches!(
            parse(r#"{"type":"start_screen_stream","monitor_index":1,"quality":"sharp"}"#),
            RemoteCommand::StartScreenStream { monitor_index: 1, quality: StreamQuality::Sharp }
        ));
        assert!(matches!(
            parse(r#"{"type":"start_screen_stream","quality":"saver"}"#),
            RemoteCommand::StartScreenStream { quality: StreamQuality::Saver, .. }
        ));
        assert!(matches!(
            parse(r#"{"type":"start_screen_stream"}"#),
            RemoteCommand::StartScreenStream { quality: StreamQuality::Balanced, .. }
        ));
    }

    #[test]
    fn video_and_sound_commands_parse() {
        assert!(matches!(
            parse(r#"{"type":"video_offer","stream_id":3,"sdp":"v=0"}"#),
            RemoteCommand::VideoOffer { stream_id: 3, sdp } if sdp == "v=0"
        ));
        assert!(matches!(parse(r#"{"type":"start_sound"}"#), RemoteCommand::StartSound));
        assert!(matches!(parse(r#"{"type":"stop_sound"}"#), RemoteCommand::StopSound));
    }

    #[test]
    fn frame_ack_parses_with_stream_id() {
        assert!(matches!(
            parse(r#"{"type":"frame_ack","stream_id":7}"#),
            RemoteCommand::FrameAck { stream_id: 7 }
        ));
    }

    #[test]
    fn key_down_and_key_up_parse() {
        assert!(matches!(
            parse(r#"{"type":"key_down","key":"alt"}"#),
            RemoteCommand::KeyDown { ref key } if key == "alt"
        ));
        assert!(matches!(
            parse(r#"{"type":"key_up","key":"alt"}"#),
            RemoteCommand::KeyUp { ref key } if key == "alt"
        ));
    }

    #[test]
    fn named_key_is_clicked() {
        assert_eq!(plan_key_press("enter", &[]), vec![KeyAction::Click(Key::Return)]);
    }

    #[test]
    fn plain_character_is_typed_as_text() {
        assert_eq!(plan_key_press("a", &[]), vec![KeyAction::Text("a".into())]);
    }

    #[test]
    fn combo_presses_modifiers_clicks_key_and_releases_in_reverse() {
        assert_eq!(
            plan_key_press("ctrl+shift+escape", &[]),
            vec![
                KeyAction::Press(Key::Control),
                KeyAction::Press(Key::Shift),
                KeyAction::Click(Key::Escape),
                KeyAction::Release(Key::Shift),
                KeyAction::Release(Key::Control),
            ]
        );
    }

    #[test]
    fn combo_does_not_touch_a_modifier_that_is_already_held() {
        // Releasing it here would silently undo the phone's locked Ctrl.
        assert_eq!(
            plan_key_press("ctrl+c", &[Key::Control]),
            vec![KeyAction::Click(Key::Unicode('c'))]
        );
    }

    #[test]
    fn character_with_held_modifier_is_clicked_not_typed() {
        // Unicode text input ignores held modifiers, so Ctrl+C would arrive as a plain "c".
        assert_eq!(
            plan_key_press("c", &[Key::Control]),
            vec![KeyAction::Click(Key::Unicode('c'))]
        );
    }

    #[test]
    fn plus_can_be_the_key_itself() {
        assert_eq!(plan_key_press("+", &[]), vec![KeyAction::Text("+".into())]);
        let clicks = |plan: &[KeyAction]| plan.iter().filter(|a| matches!(a, KeyAction::Click(_))).count();

        let zoom_in = plan_key_press("ctrl++", &[]);
        assert_eq!(zoom_in.first(), Some(&KeyAction::Press(Key::Control)));
        assert_eq!(zoom_in.last(), Some(&KeyAction::Release(Key::Control)));
        assert_eq!(clicks(&zoom_in), 1, "{zoom_in:?}");
        assert_eq!(clicks(&plan_key_press("+", &[Key::Control])), 1);
        assert_eq!(clicks(&plan_key_press("ctrl+shift++", &[])), 1);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn characters_that_take_shift_are_pressed_with_it() {
        // Depends on the keyboard layout: only checked where Shift+/ or the like types "?".
        let Some(key) = shifted_key('?') else { return };
        assert_eq!(shifted_key('a'), None);
        assert_eq!(
            plan_key_press("ctrl+?", &[]),
            vec![
                KeyAction::Press(Key::Control),
                KeyAction::Press(Key::Shift),
                KeyAction::Click(key),
                KeyAction::Release(Key::Shift),
                KeyAction::Release(Key::Control),
            ]
        );
        assert_eq!(plan_key_press("?", &[Key::Control, Key::Shift]), vec![KeyAction::Click(key)]);
    }

    #[test]
    fn unknown_key_does_nothing() {
        assert_eq!(plan_key_press("nonsense", &[]), vec![]);
        assert_eq!(plan_key_press("ctrl+nonsense", &[]), vec![]);
    }

    #[test]
    fn held_inputs_track_each_press_once_and_release_everything() {
        let mut held = HeldInputs::default();
        held.press_key(Key::Control);
        held.press_key(Key::Control);
        held.press_key(Key::Alt);
        held.press_button(Button::Left);
        held.release_key(Key::Alt);

        assert!(held.is_key_held(Key::Control));
        assert!(!held.is_key_held(Key::Alt));
        assert_eq!(held.keys(), &[Key::Control]);

        let (keys, buttons) = held.take_all();
        assert_eq!(keys, vec![Key::Control]);
        assert_eq!(buttons, vec![Button::Left]);
        assert_eq!(held.take_all(), (vec![], vec![]));
    }

    #[test]
    fn released_button_is_no_longer_held() {
        let mut held = HeldInputs::default();
        held.press_button(Button::Right);
        held.release_button(Button::Right);
        assert_eq!(held.take_all(), (vec![], vec![]));
    }

    const SECOND_MONITOR: MonitorRect = MonitorRect { x: 1920, y: -200, width: 2560, height: 1440 };

    #[test]
    fn abs_coordinates_are_offset_by_monitor_position() {
        assert_eq!(monitor_to_virtual(100, 50, Some(SECOND_MONITOR)), (2020, -150));
    }

    #[test]
    fn abs_coordinates_are_clamped_inside_the_monitor() {
        assert_eq!(
            monitor_to_virtual(2560, 1440, Some(SECOND_MONITOR)),
            (1920 + 2559, -200 + 1439)
        );
        assert_eq!(monitor_to_virtual(-5, -5, Some(SECOND_MONITOR)), (1920, -200));
    }

    #[test]
    fn abs_coordinates_pass_through_without_a_monitor() {
        assert_eq!(monitor_to_virtual(300, 400, None), (300, 400));
    }

    #[test]
    fn normalized_moves_land_on_the_exact_pixel() {
        // Two monitors side by side, the left one at negative coordinates.
        let (origin, size) = (-1920, 5760);
        for pixel in origin..origin + size {
            let n = i64::from(normalized_abs(pixel, origin, size));
            assert!((0..=65535).contains(&n));
            assert_eq!(n * i64::from(size) / 65536 + i64::from(origin), i64::from(pixel));
        }
    }

    #[test]
    fn normalized_moves_are_clamped_to_the_desktop() {
        assert_eq!(normalized_abs(-50, 0, 1920), 0);
        assert_eq!(normalized_abs(5000, 0, 1920), normalized_abs(1919, 0, 1920));
    }

    /// Moves the real pointer for a moment and puts it back, so it only runs on request.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "moves the real mouse pointer"]
    fn move_abs_reaches_the_requested_pixel() {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let position = || {
            let mut p = POINT::default();
            unsafe { GetCursorPos(&mut p) }.unwrap();
            (p.x, p.y)
        };
        let before = position();
        let mut reached = Vec::new();
        for target in [(3, 5), (641, 377), (1279, 713)] {
            send_move_abs(target.0, target.1).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            reached.push((target, position()));
        }
        send_move_abs(before.0, before.1).unwrap();
        for (target, got) in reached {
            assert_eq!(target, got);
        }
    }

    #[test]
    fn positive_dy_scrolls_down_which_is_a_negative_windows_wheel_delta() {
        assert_eq!(vertical_wheel_delta(120), -120);
        assert_eq!(vertical_wheel_delta(-30), 30);
    }

    #[test]
    fn wheel_accumulator_emits_whole_notches_and_keeps_the_remainder() {
        let mut acc = WheelAccumulator::default();
        assert_eq!(acc.add(50), 0);
        assert_eq!(acc.add(50), 0);
        assert_eq!(acc.add(50), 1); // 150 → 1 notch, 30 carried
        assert_eq!(acc.add(-60), 0); // -30
        assert_eq!(acc.add(-100), -1); // -130 → -1 notch, -10 carried
    }
}
