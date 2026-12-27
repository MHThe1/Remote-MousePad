import { useState, useEffect, useRef } from "react";
import { ws, type ConnStatus } from "./ws";
import { buildWsUrl, keyFromHash, showKeyInAddress } from "./lib/pairing";
import {
  chooseStartTarget, fetchHello, helloFromServingPc, loadSavedPc, parseHello, savePc, scanForPcs,
  subnetHosts, wsAddress, type FoundPc, type PcTarget,
} from "./lib/discovery";
import InstallHint from "./InstallHint";
import TouchpadPanel from "./panels/TouchpadPanel";
import ScreenPanel, { type Chrome } from "./panels/ScreenPanel";
import KeyboardPanel from "./panels/KeyboardPanel";
import MediaPanel from "./panels/MediaPanel";
import PowerPanel from "./panels/PowerPanel";
import AppSwitcherPanel from "./panels/AppSwitcherPanel";
import SettingsSheet from "./SettingsSheet";
import { MousePointer2, Monitor, Keyboard, Music, Power, LayoutGrid, Mouse, Settings as SettingsIcon, RefreshCw, Loader2 } from "lucide-react";
import { hapticTabChange, hapticSuccess, hapticError, hapticTap, hapticTest } from "./haptics";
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

// Which PC to connect to: a fresh QR scan (#k=), else the PC used last time, else the key in a
// home screen icon's address (?k=). If none, the PC that served this page pairs us automatically.
const servingHost = window.location.hostname;
const startTarget = chooseStartTarget({
  hashKey: keyFromHash(window.location.hash),
  queryKey: new URLSearchParams(window.location.search).get("k"),
  saved: loadSavedPc(),
  servingHost,
});

export default function App() {
  const [panel, setPanel] = useState<Panel>("touchpad");
  const [status, setStatus] = useState<ConnStatus>(ws.status);
  const [showConnect, setShowConnect] = useState(false);
  const [pc, setPc] = useState<PcTarget | null>(startTarget);
  const pcRef = useRef<PcTarget | null>(startTarget);
  const [showSettings, setShowSettings] = useState(false);
  const [chrome, setChrome] = useState<Chrome>("normal");

  /** Open the connection and remember the PC (and keep its key in the address for home screen icons). */
  const openConnection = (target: PcTarget) => {
    const url = buildWsUrl(wsAddress(target), target.key);
    if (!url) return;
    savePc(target);
    if (target.host === servingHost) showKeyInAddress(target.key);
    pcRef.current = target;
    ws.disconnect();
    ws.connect(url);
  };

  const connectTo = (target: PcTarget) => {
    openConnection(target);
    setPc(target);
    setStatus("connecting");
  };

  useEffect(() => {
    ws.setStatusChangeHandler((next, previous) => {
      setStatus(next);
      if (next === "connected") hapticSuccess();
      else if (previous === "connected") hapticError();
      if (next === "unauthorized") {
        // The PC's key changed (e.g. Reset pairing): fetch the new one and reconnect.
        const current = pcRef.current;
        const repair = current
          ? fetchHello(current.host).then((json) => parseHello(json, current.host)).catch(() => null)
          : Promise.resolve(null);
        repair.then((fresh) => {
          if (fresh && fresh.key !== current?.key) connectTo(fresh);
          else setShowConnect(true);
        });
      }
    });
    // State already starts at startTarget, so only the connection needs opening here.
    if (startTarget) openConnection(startTarget);
    else helloFromServingPc().then((found) => (found ? connectTo(found) : setShowConnect(true)));
    return () => ws.disconnect();
    // Runs once at startup; connectTo only touches refs, setters and the ws singleton.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Manual fallback: a typed pairing code and PC address. Returns an error, or null. */
  const handleManual = (server: string, key: string): string | null => {
    if (!key.trim()) return "Enter the pairing code shown on your PC.";
    const url = buildWsUrl(server, key);
    if (!url) return "The PC address should look like ws://192.168.1.5:9001";
    const address = new URL(url);
    hapticTest(); // prime vibration/audio on a real user gesture
    connectTo({ host: address.hostname, wsPort: Number(address.port) || 9001, key: key.trim() });
    setShowConnect(false);
    return null;
  };

  const handlePick = (found: FoundPc) => {
    hapticTest();
    connectTo(found);
    setShowConnect(false);
  };

  return (
    <div className={`mobile-app chrome-${chrome}`}>
      {/* Pairing / connection screen */}
      {showConnect && (
        <ConnectScreen
          current={pc}
          rejected={status === "unauthorized"}
          onPick={handlePick}
          onManual={handleManual}
          onClose={pc ? () => setShowConnect(false) : undefined}
        />
      )}

      {showSettings && <SettingsSheet onClose={() => setShowSettings(false)} />}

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
        <button
          id="btn-settings"
          className="header-icon-btn"
          aria-label="Settings"
          title="Settings"
          onClick={() => { hapticTap(); setShowSettings(true); }}
        >
          <SettingsIcon size={20} />
        </button>
      </header>

      <InstallHint />

      {/* Panel */}
      <main className="panel-area">
        {panel === "touchpad" && <TouchpadPanel />}
        {panel === "screen" && <ScreenPanel onChrome={setChrome} />}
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

/** PCs running MouseRemote on this Wi-Fi, found by asking every address for /api/hello. */
function PcList({ current, onPick }: { current: PcTarget | null; onPick: (pc: FoundPc) => void }) {
  const [found, setFound] = useState<FoundPc[]>([]);
  const [scanning, setScanning] = useState(true);

  useEffect(() => {
    let cancelled = false;
    scanForPcs(subnetHosts(servingHost), (host) => fetchHello(host), {
      concurrency: 24,
      onFound: (pc) => {
        if (!cancelled) setFound((list) => [...list.filter((p) => p.host !== pc.host), pc].sort((a, b) => a.name.localeCompare(b.name)));
      },
    }).finally(() => {
      if (!cancelled) setScanning(false);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <div className="pc-list">
      {found.map((pc) => (
        <button key={pc.host} className="pc-item" onClick={() => onPick(pc)}>
          <Monitor size={22} />
          <span className="pc-item-text">
            <span className="pc-item-name">{pc.name}</span>
            <span className="pc-item-host">{pc.host}</span>
          </span>
          {current?.host === pc.host && <span className="pc-item-current">Current</span>}
        </button>
      ))}
      {scanning ? (
        <p className="pc-list-status"><Loader2 size={16} className="animate-spin" /> Looking for PCs on your Wi-Fi…</p>
      ) : found.length === 0 ? (
        <p className="pc-list-status">
          No PCs found. Make sure MouseRemote is open on your PC and both are on the same Wi-Fi.
        </p>
      ) : null}
    </div>
  );
}

function ConnectScreen({
  current,
  rejected,
  onPick,
  onManual,
  onClose,
}: {
  current: PcTarget | null;
  rejected: boolean;
  onPick: (pc: FoundPc) => void;
  onManual: (url: string, key: string) => string | null;
  onClose?: () => void;
}) {
  const [round, setRound] = useState(0);
  const [url, setUrl] = useState(current ? wsAddress(current) : `ws://${servingHost}:9001`);
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);

  return (
    <div className="connect-overlay">
      <div className="connect-modal">
        <div className="connect-logo">
          <Mouse size={48} strokeWidth={2} />
        </div>
        <h1 className="connect-title">Choose your PC</h1>
        <p className="connect-subtitle">
          {rejected
            ? "Couldn't pair with that PC. Pick a PC below."
            : "PCs with MouseRemote open on this Wi-Fi. Tap one to connect."}
        </p>

        <PcList key={round} current={current} onPick={onPick} />

        <button id="btn-rescan" className="connect-skip" onClick={() => setRound((r) => r + 1)}>
          <RefreshCw size={14} /> Scan again
        </button>

        <details className="connect-manual">
          <summary>Enter a pairing code instead</summary>
          <label className="connect-label" htmlFor="pairing-key-input">Pairing code</label>
          <div className="connect-input-row">
            <input id="pairing-key-input" className="connect-input" type="text" value={key}
              onChange={(e) => setKey(e.target.value)} placeholder="xxxx-xxxx-xxxx-xxxx"
              autoCapitalize="off" autoCorrect="off" autoComplete="off" spellCheck={false} />
          </div>
          <label className="connect-label" htmlFor="ws-url-input">PC address</label>
          <div className="connect-input-row">
            <input id="ws-url-input" className="connect-input" type="text" value={url}
              onChange={(e) => setUrl(e.target.value)} placeholder="ws://192.168.x.x:9001"
              autoCapitalize="off" autoCorrect="off" spellCheck={false} />
          </div>
          {error && <p className="connect-error">{error}</p>}
          <button id="btn-connect" className="connect-btn" onClick={() => setError(onManual(url, key))}>
            Connect
          </button>
        </details>

        {onClose && (
          <button id="btn-close-connect" className="connect-skip" onClick={onClose}>
            Cancel
          </button>
        )}
      </div>
    </div>
  );
}
