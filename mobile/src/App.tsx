import { useState, useEffect } from "react";
import { ws, type ConnStatus } from "./ws";
import { buildWsUrl, defaultServerUrl, loadKey, saveKey, takeKeyFromLocation } from "./lib/pairing";
import TouchpadPanel from "./panels/TouchpadPanel";
import ScreenPanel from "./panels/ScreenPanel";
import KeyboardPanel from "./panels/KeyboardPanel";
import MediaPanel from "./panels/MediaPanel";
import PowerPanel from "./panels/PowerPanel";
import AppSwitcherPanel from "./panels/AppSwitcherPanel";
import { MousePointer2, Monitor, Keyboard, Music, Power, LayoutGrid, Mouse, Volume2, VolumeOff, Vibrate } from "lucide-react";
import { hapticTabChange, hapticSuccess, hapticError, hapticTest, canVibrate, isIOS, getHapticAudio, setHapticAudio } from "./haptics";
import "./index.css";

type Panel = "touchpad" | "screen" | "keyboard" | "media" | "power" | "apps";

const TABS: { id: Panel; icon: React.ReactNode; label: string }[] = [
  { id: "touchpad", icon: <MousePointer2 size={24} />, label: "Mouse" },
  { id: "screen", icon: <Monitor size={24} />, label: "Screen" },
  { id: "keyboard", icon: <Keyboard size={24} />, label: "Keys" },
  { id: "media", icon: <Music size={24} />, label: "Media" },
  { id: "power", icon: <Power size={24} />, label: "Power" },
  { id: "apps", icon: <LayoutGrid size={24} />, label: "Apps" },
];

const STATUS_LABEL: Record<ConnStatus, string> = {
  connected: "Connected",
  connecting: "Connecting...",
  unauthorized: "Not paired",
};

// The desktop QR code opens this page with #k=<pairing key>; remember it and clean the URL.
const initialKey = takeKeyFromLocation() ?? loadKey();
const initialServer = defaultServerUrl();

export default function App() {
  const [panel, setPanel] = useState<Panel>("touchpad");
  const [status, setStatus] = useState<ConnStatus>(ws.status);
  const [showConnect, setShowConnect] = useState(!initialKey);
  const [pairingKey, setPairingKey] = useState(initialKey ?? "");
  const [serverUrl, setServerUrl] = useState(initialServer);
  const [audioHaptic, setAudioHaptic] = useState(getHapticAudio);

  useEffect(() => {
    ws.setStatusChangeHandler((next, previous) => {
      setStatus(next);
      if (next === "connected") hapticSuccess();
      else if (previous === "connected" || next === "unauthorized") hapticError();
      if (next === "unauthorized") setShowConnect(true);
    });
    const url = initialKey ? buildWsUrl(initialServer, initialKey) : null;
    if (url) ws.connect(url);
    return () => ws.disconnect();
  }, []);

  /** Returns an error message to show, or null once connecting. */
  const handleConnect = (server: string, key: string): string | null => {
    if (!key.trim()) return "Enter the pairing code shown on your PC.";
    const url = buildWsUrl(server, key);
    if (!url) return "The PC address should look like ws://192.168.1.5:9001";
    hapticTest(); // prime vibration/audio on a real user gesture
    saveKey(key.trim());
    setPairingKey(key.trim());
    setServerUrl(server.trim());
    setStatus("connecting");
    ws.disconnect();
    ws.connect(url);
    setShowConnect(false);
    return null;
  };

  return (
    <div className="mobile-app">
      {/* Pairing / connection screen */}
      {showConnect && (
        <ConnectScreen
          defaultUrl={serverUrl}
          defaultKey={pairingKey}
          rejected={status === "unauthorized"}
          onConnect={handleConnect}
          onClose={pairingKey ? () => setShowConnect(false) : undefined}
        />
      )}

      {/* Header */}
      <header className="mobile-header">
        <div className="mobile-logo">
          <Mouse size={24} strokeWidth={2.5} className="logo-icon" />
          MouseRemote
        </div>
        <button
          id="btn-connection"
          className={`conn-badge ${status === "connected" ? "conn" : "disconn"}`}
          onClick={() => setShowConnect(true)}
          title="Connection settings"
        >
          <span className="conn-dot"></span>
          {STATUS_LABEL[status]}
        </button>
        {/* Haptic / Audio indicator — tap to toggle on iOS, test on Android */}
        <button
          id="btn-haptic-test"
          className={`haptic-indicator ${isIOS && !audioHaptic ? "haptic-muted" : ""}`}
          title={
            canVibrate ? "Tap to test vibration" :
              isIOS ? (audioHaptic ? "Tap sounds ON — tap to mute" : "Tap sounds OFF — tap to enable") :
                "No haptic support"
          }
          onClick={() => {
            if (isIOS) {
              const next = !audioHaptic;
              setHapticAudio(next);
              setAudioHaptic(next);
              if (next) hapticTest();
            } else {
              hapticTest();
            }
          }}
        >
          {canVibrate ? <Vibrate size={20} /> : isIOS ? (audioHaptic ? <Volume2 size={20} /> : <VolumeOff size={20} />) : ""}
        </button>
      </header>

      {/* Panel */}
      <main className="panel-area">
        {panel === "touchpad" && <TouchpadPanel />}
        {panel === "screen" && <ScreenPanel />}
        {panel === "keyboard" && <KeyboardPanel />}
        {panel === "media" && <MediaPanel />}
        {panel === "power" && <PowerPanel />}
        {panel === "apps" && <AppSwitcherPanel />}
      </main>

      {/* Bottom Tab Bar */}
      <nav className="tab-bar">
        {TABS.map((t) => (
          <button
            key={t.id}
            id={`tab-${t.id}`}
            className={`tab-btn ${panel === t.id ? "active" : ""}`}
            onClick={() => { hapticTabChange(); setPanel(t.id); }}
          >
            <div className="tab-icon-wrapper">
              <span className="tab-icon">{t.icon}</span>
            </div>
            <span className="tab-label">{t.label}</span>
          </button>
        ))}
      </nav>
    </div>
  );
}

function ConnectScreen({
  defaultUrl,
  defaultKey,
  rejected,
  onConnect,
  onClose,
}: {
  defaultUrl: string;
  defaultKey: string;
  rejected: boolean;
  onConnect: (url: string, key: string) => string | null;
  onClose?: () => void;
}) {
  const [url, setUrl] = useState(defaultUrl);
  const [key, setKey] = useState(defaultKey);
  const [error, setError] = useState<string | null>(null);

  return (
    <div className="connect-overlay">
      <div className="connect-modal">
        <div className="connect-logo">
          <Mouse size={48} strokeWidth={2} />
        </div>
        <h1 className="connect-title">Pair with your PC</h1>
        <p className="connect-subtitle">
          {rejected
            ? "Your PC didn't accept this pairing code. Scan the QR code in the MouseRemote desktop app again, or type the code it shows."
            : "Scan the QR code in the MouseRemote desktop app, or type the pairing code it shows."}
        </p>

        <label className="connect-label" htmlFor="pairing-key-input">Pairing code</label>
        <div className="connect-input-row">
          <input
            id="pairing-key-input"
            className="connect-input"
            type="text"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder="xxxx-xxxx-xxxx-xxxx"
            autoCapitalize="off"
            autoCorrect="off"
            autoComplete="off"
            spellCheck={false}
          />
        </div>

        <label className="connect-label" htmlFor="ws-url-input">PC address</label>
        <div className="connect-input-row">
          <input
            id="ws-url-input"
            className="connect-input"
            type="text"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="ws://192.168.x.x:9001"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
          />
        </div>

        {error && <p className="connect-error">{error}</p>}

        <button
          id="btn-connect"
          className="connect-btn"
          onClick={() => setError(onConnect(url, key))}
        >
          Connect
        </button>
        {onClose && (
          <button id="btn-close-connect" className="connect-skip" onClick={onClose}>
            Cancel
          </button>
        )}
      </div>
    </div>
  );
}
