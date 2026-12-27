import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import {
  Ellipsis, Hand, Keyboard as KeyboardIcon, Maximize, Minimize, Monitor, Mouse, MousePointer2, WifiOff, Lock,
} from "lucide-react";
import { ws } from "../ws";
import { hapticModeChange, hapticTap } from "../haptics";
import {
  NO_MODS, clearOnce, composeKey, lockedMods, modifierCommands, nextModState, type Mod, type ModMap,
} from "../lib/modifiers";
import { settingsStore } from "../lib/settings";
import { physicalKeyCommand } from "../lib/typing";
import { useSettings } from "../lib/useSettings";
import KeyBar from "./screen/KeyBar";
import MoreSheet, { GestureList } from "./screen/MoreSheet";
import MouseButtons from "./screen/MouseButtons";
import { ScreenStage, type StageState } from "./screen/ScreenStage";

/** How much of the app's own frame to show around this tab. */
export type Chrome = "normal" | "typing" | "immersive";

const HINT_KEY = "mr_screen_hint";

function hintSeen(): boolean {
  try {
    return localStorage.getItem(HINT_KEY) === "seen";
  } catch {
    return true; // storage blocked: don't show it on every visit
  }
}

/** Fill the phone's screen where the browser allows it (Android); iPhones just lose the app's bars. */
async function enterFullscreen() {
  try {
    await document.documentElement.requestFullscreen?.({ navigationUI: "hide" });
    await (screen.orientation as ScreenOrientation & { lock?: (o: string) => Promise<void> }).lock?.("landscape");
  } catch {
    // Not supported here.
  }
}

const NOTICES: Record<Exclude<StageState["status"], "live">, { icon: React.ReactNode; title: string; text?: string }> = {
  loading: { icon: <Monitor size={40} strokeWidth={1.5} />, title: "Connecting to your screen…" },
  offline: { icon: <WifiOff size={40} strokeWidth={1.5} />, title: "Connection lost", text: "Reconnecting by itself…" },
  blocked: {
    icon: <Lock size={40} strokeWidth={1.5} />,
    title: "Windows is hiding this screen",
    text: "It's locked or showing an admin prompt. Continue on the PC itself.",
  },
};

export default function ScreenPanel({ onChrome }: { onChrome: (chrome: Chrome) => void }) {
  const [stage] = useState(() => new ScreenStage());
  const { status, monitors, monitor, zoom, maxZoom, video } = useSyncExternalStore(stage.subscribe, stage.getState);
  const { screenPointer, screenButtons } = useSettings();
  const [mods, setMods] = useState<ModMap>(NO_MODS);
  const modsRef = useRef(mods);
  const [typing, setTyping] = useState(false);
  const [more, setMore] = useState(false);
  const [pip, setPip] = useState(false);
  const [pipPos, setPipPos] = useState({ right: 16, top: 128 });
  const pipDrag = useRef<{ x: number; y: number; right: number; top: number } | null>(null);
  const [immersive, setImmersive] = useState(false);
  const [bars, setBars] = useState(true); // immersive: controls shown over the picture
  const [hint, setHint] = useState(() => !hintSeen());

  const surfaceRef = useRef<HTMLDivElement>(null);
  const screenRef = useRef<HTMLCanvasElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const pointerRef = useRef<HTMLCanvasElement>(null);
  const ringRef = useRef<HTMLDivElement>(null);

  useEffect(() => stage.attach({
    surface: surfaceRef.current!,
    screen: screenRef.current!,
    video: videoRef.current!,
    pointer: pointerRef.current!,
    ring: ringRef.current!,
  }), [stage]);

  /* ── Modifiers (Ctrl, Alt...) shared by keys and clicks ──── */
  const changeMods = useCallback((next: ModMap) => {
    modsRef.current = next;
    setMods(next);
  }, []);

  const tapModifier = (mod: Mod) => {
    const from = modsRef.current[mod];
    const to = nextModState(from);
    for (const cmd of modifierCommands(mod, from, to)) ws.send(cmd);
    changeMods({ ...modsRef.current, [mod]: to });
  };

  const sendKey = useCallback((key: string) => {
    ws.send({ type: "key_press", key: composeKey(key, modsRef.current) });
    changeMods(clearOnce(modsRef.current));
  }, [changeMods]);

  useEffect(() => {
    stage.setModifierSource(() => {
      const once = (Object.keys(modsRef.current) as Mod[]).filter((m) => modsRef.current[m] === "once");
      if (once.length > 0) changeMods(clearOnce(modsRef.current));
      return once;
    });
    // The PC lets go of held keys when the connection drops.
    const removeStatus = ws.addStatusHandler((next) => {
      if (next !== "connected") changeMods(NO_MODS);
    });
    return () => {
      removeStatus();
      for (const m of lockedMods(modsRef.current)) ws.send({ type: "key_up", key: m });
    };
  }, [stage, changeMods]);

  /* ── A real keyboard (tablet, or the remote open on a computer) ── */
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || document.querySelector('[role="dialog"], .connect-overlay')) return;
      const cmd = physicalKeyCommand({
        key: e.key, ctrlKey: e.ctrlKey, altKey: e.altKey, shiftKey: e.shiftKey, metaKey: e.metaKey,
        altGraph: e.getModifierState("AltGraph"),
      });
      if (!cmd) return;
      e.preventDefault();
      ws.send(cmd);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  /* ── Full screen, and room for the phone's keyboard ──────── */
  useEffect(() => {
    onChrome(immersive ? "immersive" : typing ? "typing" : "normal");
  }, [immersive, typing, onChrome]);
  useEffect(() => () => onChrome("normal"), [onChrome]);

  useEffect(() => {
    const viewport = window.visualViewport;
    if (!typing || !viewport) return;
    // The keyboard covers the page; shrink the app to the part that is still visible.
    const style = document.documentElement.style;
    const fit = () => {
      style.setProperty("--app-h", `${viewport.height}px`);
      style.setProperty("--app-top", `${viewport.offsetTop}px`);
    };
    fit();
    viewport.addEventListener("resize", fit);
    viewport.addEventListener("scroll", fit);
    return () => {
      viewport.removeEventListener("resize", fit);
      viewport.removeEventListener("scroll", fit);
      style.removeProperty("--app-h");
      style.removeProperty("--app-top");
    };
  }, [typing]);

  useEffect(() => {
    // Leaving full screen with a system gesture brings the app's bars back too.
    const onChange = () => {
      if (!document.fullscreenElement) setImmersive(false);
    };
    document.addEventListener("fullscreenchange", onChange);
    return () => {
      document.removeEventListener("fullscreenchange", onChange);
      if (document.fullscreenElement) void document.exitFullscreen();
    };
  }, []);

  const toggleImmersive = () => {
    hapticModeChange();
    if (immersive) {
      if (document.fullscreenElement) void document.exitFullscreen();
    } else {
      setPip(false);
      setBars(false);
      void enterFullscreen();
    }
    setImmersive(!immersive);
  };

  const closeHint = () => {
    try {
      localStorage.setItem(HINT_KEY, "seen");
    } catch {
      // Storage blocked: it just shows again next time.
    }
    setHint(false);
  };

  const trackpad = screenPointer === "trackpad";
  const notice = status === "live" ? null : NOTICES[status];
  const showBars = !immersive || bars;

  return (
    <div className={`screen-stream-panel ${immersive ? "immersive" : ""}`}>
      {monitors.length > 1 && showBars && (
        <div className="monitor-picker">
          {monitors.map((m) => (
            <button key={m.index} id={`monitor-chip-${m.index}`}
              className={`monitor-chip ${monitor === m.index ? "active" : ""}`}
              onClick={() => { hapticTap(); stage.selectMonitor(m.index); }}>
              <Monitor size={14} />
              {m.name || `Display ${m.index + 1}`}
              {m.is_primary && <span className="monitor-primary-badge">●</span>}
            </button>
          ))}
        </div>
      )}

      <div className={pip ? "screen-view pip" : "screen-view"} style={pip ? pipPos : undefined}>
        {pip && (
          <div className="pip-drag-handle"
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              pipDrag.current = { x: e.clientX, y: e.clientY, ...pipPos };
            }}
            onPointerMove={(e) => {
              const from = pipDrag.current;
              if (!from) return;
              setPipPos({
                right: Math.max(8, from.right - (e.clientX - from.x)),
                top: Math.max(8, from.top + (e.clientY - from.y)),
              });
            }}
            onPointerUp={() => { pipDrag.current = null; }}
            onPointerCancel={() => { pipDrag.current = null; }}>
            <span className="pip-handle-dots">⋮⋮</span>
            <button className="pip-expand-btn" onClick={() => setPip(false)} aria-label="Back to full view">⛶</button>
          </div>
        )}
        <div ref={surfaceRef} id="screen-surface" className="screen-surface">
          <video ref={videoRef} className="screen-picture screen-video" muted playsInline autoPlay
            disablePictureInPicture aria-label="Your PC's screen" />
          <canvas ref={screenRef} className="screen-picture" aria-label="Your PC's screen" />
          <canvas ref={pointerRef} className="screen-pointer" />
          <div ref={ringRef} className="screen-hold-ring" />
          {notice && (
            <div className="screen-notice" role="status">
              {notice.icon}
              <strong>{notice.title}</strong>
              {notice.text && <span>{notice.text}</span>}
            </div>
          )}
        </div>
        {hint && !notice && !pip && (
          <div className="screen-hint">
            <strong>Control your PC by touch</strong>
            <GestureList mode={screenPointer} />
            <button id="screen-hint-close" className="keybar-key" onClick={closeHint}>Got it</button>
          </div>
        )}
        {immersive && (
          <button id="btn-screen-bars" className={`screen-bars-toggle ${bars ? "active" : ""}`}
            aria-label={bars ? "Hide controls" : "Show controls"} onClick={() => { hapticTap(); setBars(!bars); }}>
            <Ellipsis size={20} />
          </button>
        )}
      </div>

      {showBars && (
        <div className="screen-controls">
          {screenButtons && <MouseButtons control={stage.control} />}
          {typing && <KeyBar mods={mods} onModifier={tapModifier} onKey={sendKey} />}
          <div className="screen-toolbar">
            <button id="btn-screen-mode" className="screen-tool wide" onClick={() => {
              hapticModeChange();
              settingsStore.set({ screenPointer: trackpad ? "touch" : "trackpad" });
            }} title={trackpad ? "Your finger moves the pointer" : "Your finger clicks where it touches"}>
              {trackpad ? <MousePointer2 size={18} /> : <Hand size={18} />}
              <span>{trackpad ? "Trackpad" : "Touch"}</span>
            </button>
            <button id="btn-screen-kb" className={`screen-tool ${typing ? "active" : ""}`} aria-label="Keyboard"
              aria-pressed={typing} onClick={() => { hapticTap(); setTyping(!typing); }}>
              <KeyboardIcon size={20} />
            </button>
            <button id="btn-screen-buttons" className={`screen-tool ${screenButtons ? "active" : ""}`}
              aria-label="Mouse buttons" aria-pressed={screenButtons}
              onClick={() => { hapticTap(); settingsStore.set({ screenButtons: !screenButtons }); }}>
              <Mouse size={20} />
            </button>
            <button id="btn-zoom-reset" className={`screen-tool ${zoom > 1 ? "active" : ""}`}
              aria-label={`Zoom ${zoom} times. Show the whole screen`}
              onClick={() => { hapticTap(); stage.control.resetView(); }}>
              {zoom.toFixed(1)}×
            </button>
            <button id="btn-screen-more" className="screen-tool" aria-label="Shortcuts and more"
              onClick={() => { hapticTap(); setMore(true); }}>
              <Ellipsis size={20} />
            </button>
            <button id="btn-screen-full" className={`screen-tool ${immersive ? "active" : ""}`}
              aria-label={immersive ? "Leave full screen" : "Full screen"} onClick={toggleImmersive}>
              {immersive ? <Minimize size={20} /> : <Maximize size={20} />}
            </button>
          </div>
        </div>
      )}

      {more && (
        <MoreSheet mode={screenPointer} zoom={zoom} maxZoom={maxZoom} pip={pip} video={video}
          onZoom={(z) => stage.control.zoom(z)}
          onPip={() => { if (immersive) toggleImmersive(); setPip(!pip); }}
          onKey={sendKey} onClose={() => setMore(false)} />
      )}
    </div>
  );
}
