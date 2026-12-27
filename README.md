# MouseRemote 🖱️

Use your phone as a wireless mouse, keyboard and remote for your Windows PC. Free and open source: no subscriptions, no account, and nothing to install on your phone.

🌐 **Website: [mouseremote.vercel.app](https://mouseremote.vercel.app/)**

[![Build](https://github.com/MHThe1/Remote-MousePad/actions/workflows/build.yml/badge.svg)](https://github.com/MHThe1/Remote-MousePad/actions/workflows/build.yml)

## ⬇️ Download

### [Download MouseRemote for Windows](https://github.com/MHThe1/Remote-MousePad/releases/latest/download/MouseRemote-Setup.exe)

Works on Windows 10 and 11, with any iPhone or Android phone. Older versions and release notes are on the [Releases page](https://github.com/MHThe1/Remote-MousePad/releases); the [website](https://mouseremote.vercel.app/) has a tour of the app.

## Set up in 5 minutes

### On your PC

1. **Open the file you downloaded** (`MouseRemote-Setup.exe`, usually in your Downloads folder).
   - If your browser says the file *isn't commonly downloaded*, choose **Keep**.
   - If Windows shows **"Windows protected your PC"**, click **More info**, then **Run anyway**.
     This appears because MouseRemote isn't code-signed (signing certificates cost money); it doesn't mean the app is harmful.
2. **Click through the installer.** When it finishes, MouseRemote opens and shows a QR code
   (if it doesn't, open **MouseRemote** from the Start menu).
3. **When Windows Firewall asks about MouseRemote**, tick **Private networks** and click **Allow access**.
   Without this, your phone can't reach your PC.

### On your phone

4. **Connect your phone to the same Wi-Fi as your PC.**
5. **Point your phone's camera at the QR code** on your PC and tap the link that appears.
   The remote opens in your phone's browser and connects by itself. No code to type.
6. **Done!** Drag your finger on the touchpad to move the mouse; tap to click.

**Tip:** Add the remote to your home screen so it opens like an app, already paired:
on iPhone tap **Share → Add to Home Screen**, on Android tap **⋮ → Add to Home screen**.
(The remote shows this tip the first time; on iPhone it then opens full screen, without the browser bars.)

### Next time

Open **MouseRemote** from the Start menu on your PC, then open the remote on your phone. It reconnects by itself.
Keep the MouseRemote window open while you use your phone (minimising it is fine); closing it disconnects the phone.

## What you can do

| Tab | What it does |
|---|---|
| 🖱️ **Mouse** | Touchpad: drag to move, tap to click, two fingers to scroll. Left, middle and right buttons. |
| 🖥️ **Screen** | See your PC's screen as live video and control it by touch: click, drag, scroll, type, zoom. Hear its sound, and send files both ways. See [below](#the-screen-tab). |
| ⌨️ **Keys** | Type on your PC, use shortcuts (copy, paste, undo…) and special keys, and share the clipboard between phone and PC. Tap Ctrl / Alt / Shift / Win once for the next key, twice to hold it (handy for Alt+Tab). |
| 🎵 **Media** | Play/pause, next/previous track, volume and mute. |
| ⚡ **Power** | Lock, sleep, restart or shut down the PC (restart and shut down ask first). |
| 🪟 **Apps** | Remotes for popular apps, and a list of open windows to switch to. |
| ⚙️ **Settings** | Pointer speed, acceleration, tap to click, scroll speed and direction, screen quality, vibration or click sounds. Saved separately on each phone. |

### The Screen tab

The button at the bottom left switches between two ways to control the PC:

| | **Touch**: act where your finger is | **Trackpad**: your finger moves the pointer |
|---|---|---|
| Click / double click | Tap / double tap | Tap / double tap |
| Right click | Hold, then lift | Two-finger tap |
| Drag, select text, move windows | Hold, then move | Tap, then hold and move |
| Scroll | Swipe, or two fingers | Two fingers |
| Zoom | Pinch (then swipe to look around) | Pinch |

The other buttons open the phone's keyboard, show or hide the mouse buttons, show the whole screen
again after zooming, and fill the phone's screen. **⋯** has shortcuts and:

- **Send files to PC** saves them in the PC's Downloads folder and copies them, so you can paste them anywhere.
- **Get copied files** fetches the files you copied on the PC (Ctrl+C in Explorer).
- **Play the PC's sound here** while the tab is open.

The lock screen and admin prompts can't be shown or controlled: Windows hides them from other programs.

Phones pair automatically: no code to type, and a PC restart doesn't undo it. With several PCs,
tap the connection badge at the top of the remote to see every PC running MouseRemote on your
Wi-Fi and switch between them.

**Good to know:** because pairing needs no confirmation, any phone on the same Wi-Fi can find and
control your PC while MouseRemote is open. Use it on networks you trust, like your home Wi-Fi,
and close MouseRemote on public or shared Wi-Fi.

## Troubleshooting

- **The phone doesn't connect**
  - Make sure the phone and PC are on the same Wi-Fi (not mobile data, not a guest network).
  - Make sure the MouseRemote window is open on the PC.
  - Allow MouseRemote through Windows Firewall: open **Start**, type *Allow an app through Windows Firewall*,
    click **Change settings**, and tick **Private** next to MouseRemote.
  - If the PC uses a VPN, turn it off and scan the QR code again.
- **It connected to the wrong PC** — Tap the connection badge at the top of the remote and pick your PC from the list.
- **The home screen icon looks wrong** — iPhones keep the icon from when it was added. Remove it and add it again.
- **The Screen tab is slow or blurry** — Open ⚙ Settings and pick **Saver** for weak Wi-Fi, or **Sharp** for a clearer picture.
  Then tap **⋯** in the Screen tab: under *View* it says whether you're getting live video or separate images, which are slower. If it's images:
  - Allow MouseRemote through Windows Firewall as described above.
  - An iPhone in Low Power Mode doesn't start live video.
  - Windows "N" editions need Microsoft's free *Media Feature Pack* (Settings → Optional features).
- **No sound from the PC** — On an iPhone, check the mute switch. Otherwise touch the picture once: phones only allow sound after a touch.

---

## For developers

### Prerequisites

- Windows 10/11
- [Rust](https://rustup.rs/) 1.89+
- [Node.js](https://nodejs.org/) 22.18+

### Development

```bash
# Install dependencies
npm install
npm --prefix mobile install

# Run the desktop app in dev mode (builds the phone UI first)
npm run tauri dev

# Run the tests
cd src-tauri && cargo test && cd ..
npm --prefix mobile test
```

In dev mode the PC serves `mobile/dist` straight from disk, so after `npm run build:mobile`
a reload on the phone picks up the change without restarting the app.
Dev builds are unoptimised, so the Screen tab is slow there; judge streaming performance on a
release build. To try the phone UI against this PC without installing anything (it uses ports of its
own), run `cargo test --release dev_server -- --ignored --nocapture` in `src-tauri` and open
`http://<your PC's address>:19000`.

### Building the installers

```bash
npm run tauri build
```

The installers (`.msi` and `-setup.exe`) land in `src-tauri/target/release/bundle/`. The phone
UI is compiled into `mouse-remote.exe`, so the installed app needs no extra files.

### Continuous builds and releases

[`.github/workflows/build.yml`](.github/workflows/build.yml) runs the tests and builds the installers
on every push to `main` and on every pull request; the installers are attached to each run.

To publish a release:

1. Set the new version in `src-tauri/tauri.conf.json` (e.g. `0.2.0`) and commit it.
2. Tag and push: `git tag v0.2.0 && git push origin v0.2.0`

The workflow then publishes a GitHub Release with `MouseRemote-Setup.exe` and `MouseRemote.msi`
(fixed names, so the download link at the top always serves the newest release) and
the notes from [`.github/release-notes.md`](.github/release-notes.md). It refuses to publish if
the tag doesn't match the version in `tauri.conf.json`.

### Architecture

```
PC (Tauri desktop app)                         Phone (any browser)
├── HTTP server :9000 ──── phone UI ────────►  React app (built into the .exe)
├── WebSocket server :9001 ◄── commands ─────  touch, keys, settings
│     (pairing key required)  ── pointer, sound, JPEG ►  canvas, Web Audio
├── WebRTC over UDP ─────── live video ──────►  <video> (H.264)
├── GET :9000/api/hello ───────────────────►  name + key (automatic pairing, PC list)
├── /api/files/<ticket> ◄── files both ways ►  one-time addresses from the WebSocket
├── enigo + Win32 SendInput (mouse, keyboard, media)
├── Desktop Duplication → Media Foundation (video), xcap (JPEG)
└── WASAPI loopback (sound)
```

The desktop app generates a random pairing key (saved in `%APPDATA%\com.mouseremote.app\pairing_key`,
so it survives restarts). The WebSocket server rejects connections without it. Pairing needs no
confirmation: `GET /api/hello` on port 9000 returns the PC's name and key to any client, and the
phone asks every address in its /24 subnet to list the PCs on the Wi-Fi. Browsers only let pages
from private-network addresses read that answer (CORS), and the WebSocket server refuses
connections opened by web pages outside the local network, so websites can't take control.

**The picture** starts as JPEG frames over the WebSocket, which work everywhere. The phone then sends
a WebRTC offer; once video is on its screen it stops acknowledging JPEG frames, so the PC stops
sending them (at most 2 are ever in flight). If video breaks off, the phone asks for a new stream,
gets images at once and tries video again after 5 seconds. Video is encoded by the graphics card
where possible, otherwise by the encoder that comes with Windows. Its bitrate follows the measured
Wi-Fi speed; below 2 Mbit/s the picture also gets smaller (1280 pixels wide, below 1 Mbit/s 960) until
the connection has been faster for a few seconds. A still screen is sharpened for a few frames and
then costs nothing. The PC's pointer is sent separately and drawn by the phone.

**Files** need a ticket that the PC hands out over the paired WebSocket: a random address, good for
one file and one hour. The phone can only fetch files that were copied on the PC.

### Project structure

```
MouseRemote/
├── .github/                  # Build workflow and release notes
├── src/                      # Desktop window UI (React): QR code, pairing code, status
├── src-tauri/                # Rust backend
│   └── src/
│       ├── lib.rs            # Tauri app entry, desktop commands
│       ├── ws_server.rs      # WebSocket server (port 9001): pairing check, commands
│       ├── pairing.rs        # Pairing key, Origin checks
│       ├── screen_stream.rs  # JPEG frames: capture thread, encoding, flow control
│       ├── video/            # Live video: capture, colour conversion, H.264, WebRTC
│       ├── cursor.rs         # The PC's pointer: position and shape
│       ├── sound.rs          # The PC's sound
│       ├── files.rs          # File transfer
│       ├── input_handler.rs  # Mouse / keyboard / media / power
│       ├── http_server.rs    # Serves the phone UI built into the .exe (port 9000)
│       ├── window_manager.rs # Lists and focuses open windows
│       └── dev_server.rs     # Runs the servers without the app, for trying things out
├── mobile/                   # Phone app (React + Vite)
│   ├── icons/                # App icon source + generate-icons.ps1
│   └── src/
│       ├── ws.ts             # WebSocket client (reconnects, binary frames)
│       ├── SettingsSheet.tsx # Settings
│       ├── lib/              # Logic without UI: gestures, zoom, video, sound, files, settings... (+ tests)
│       └── panels/           # One file per tab; screen/ has the Screen tab's parts
└── docs/superpowers/         # Design notes and implementation plans
```

## License

MIT — do whatever you want with it.
