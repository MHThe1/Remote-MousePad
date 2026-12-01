# MouseRemote 🖱️

A self-hosted, open-source alternative to Remote Mouse. Control your PC wirelessly from your phone — no subscriptions, no limitations.

## Features

- 🖱️ **Touchpad** — Drag to move cursor, tap to click, two-finger scroll
- ⌨️ **Keyboard** — Text input, shortcuts (Ctrl+C/V/Z...), special keys
- 🎵 **Media Control** — Play/Pause, Next/Prev track, Volume, Mute
- ⚡ **Power Panel** — Sleep, Lock, Restart, Shutdown (with confirmation)
- 🪟 **App Switcher** — List + focus any open window on your PC
- ⚙️ **Settings** — Pointer speed, acceleration, tap to click, scroll speed and direction, screen quality, vibration / click sounds (saved per phone)

## Architecture

```
PC (Tauri Desktop App)              Phone (Browser)
├── WebSocket Server :9001   ◄────  WebSocket Client
├── HTTP Server :9000        ────►  Mobile PWA (React)
└── enigo (input simulation)
```

The phone opens `http://<PC-IP>:9000` in any browser — no app install needed.

## Getting Started

### Prerequisites
- [Rust](https://rustup.rs/) (1.75+)
- [Node.js](https://nodejs.org/) (18+)
- Windows 10/11

### Development

```bash
# Install dependencies
npm install
npm --prefix mobile install

# Run the Tauri desktop app (dev mode) — builds the phone UI first
npm run tauri dev

# Run the tests
cd src-tauri && cargo test && cd ..
npm --prefix mobile test
```

### Building an installer

```bash
npm run tauri build
```

The installers land in `src-tauri/target/release/bundle/`. The phone UI is compiled into
`mouse-remote.exe`, so the installed app needs no extra files. In dev mode the server reads
`mobile/dist` from disk instead, so after `npm run build:mobile` a phone reload picks up the
change without restarting the app.

### Usage

1. Launch the **MouseRemote** desktop app on your PC
2. Scan the QR code shown in the app — it pairs your phone automatically.
   Or open `http://<LAN-IP>:9000` on your phone and type the pairing code the app shows.
3. The phone remembers the pairing, so next time it connects on its own
4. Use the tabs to switch between Mouse, Keyboard, Media, Power, and Apps

### Security

Only paired phones can control the PC. The desktop app generates a random pairing key
(saved in `%APPDATA%\com.mouseremote.app\pairing_key`) and puts it in the QR code; the
server rejects WebSocket connections without it, and refuses connections opened by web
pages other than its own. **Reset pairing** in the desktop app issues a new key and
disconnects every phone — use it if someone else may have seen the QR code.

## Project Structure

```
MouseRemote/
├── src/                    # Desktop Tauri UI (React)
├── src-tauri/              # Rust backend
│   └── src/
│       ├── lib.rs          # Tauri app entry
│       ├── ws_server.rs    # WebSocket server (port 9001)
│       ├── pairing.rs      # Pairing key + Origin checks
│       ├── http_server.rs  # Serves the phone UI built into the .exe (port 9000)
│       ├── input_handler.rs # Mouse/keyboard/media/power via enigo
│       └── window_manager.rs # Windows EnumWindows API
└── mobile/                 # Mobile PWA (React + Vite)
    └── src/
        ├── ws.ts           # WebSocket client singleton
        └── panels/         # All control panels
```

## License

MIT — do whatever you want with it.
