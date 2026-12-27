import { Minus, PictureInPicture, Plus, X } from "lucide-react";
import { hapticTap } from "../../haptics";
import { settingsStore, type ScreenPointer } from "../../lib/settings";
import { useSettings } from "../../lib/useSettings";
import { Toggle } from "../../SettingsSheet";
import FileTransfer from "./FileTransfer";

const SHORTCUTS = [
  { label: "Start menu", key: "win" },
  { label: "Desktop", key: "win+d" },
  { label: "All windows", key: "win+tab" },
  { label: "Last window", key: "alt+tab" },
  { label: "Close window", key: "alt+f4" },
  { label: "Task Manager", key: "ctrl+shift+escape" },
  { label: "Copy", key: "ctrl+c" },
  { label: "Paste", key: "ctrl+v" },
  { label: "Undo", key: "ctrl+z" },
  { label: "Explorer", key: "win+e" },
  { label: "Search", key: "win+s" },
  { label: "Snip screen", key: "win+shift+s" },
];

const GESTURES: Record<ScreenPointer, [string, string][]> = {
  touch: [
    ["Tap / double tap", "Click / double click there"],
    ["Hold, then lift", "Right click"],
    ["Hold, then move", "Drag"],
    ["Swipe", "Scroll the page, or move the view when zoomed in"],
    ["Two fingers", "Scroll, or pinch to zoom"],
  ],
  trackpad: [
    ["Move one finger", "Move the pointer"],
    ["Tap / double tap", "Click / double click"],
    ["Two-finger tap", "Right click"],
    ["Tap, then hold and move", "Drag"],
    ["Two fingers", "Scroll, or pinch to zoom"],
  ],
};

export function GestureList({ mode }: { mode: ScreenPointer }) {
  return (
    <dl className="gesture-list">
      {GESTURES[mode].map(([gesture, action]) => (
        <div key={gesture}>
          <dt>{gesture}</dt>
          <dd>{action}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Less-used Screen tab actions: PC shortcuts, files, sound, one-handed zoom, mini view, gestures. */
export default function MoreSheet({ mode, zoom, maxZoom, pip, video, onZoom, onPip, onKey, onClose }: {
  mode: ScreenPointer;
  zoom: number;
  maxZoom: number;
  pip: boolean;
  /** Showing live video rather than separate images. */
  video: boolean;
  onZoom: (zoom: number) => void;
  onPip: () => void;
  onKey: (key: string) => void;
  onClose: () => void;
}) {
  const { screenSound } = useSettings();
  return (
    <div className="settings-overlay" onClick={onClose}>
      <div className="settings-sheet" role="dialog" aria-modal="true" aria-labelledby="screen-more-title"
        onClick={(e) => e.stopPropagation()}>
        <div className="settings-header">
          <h2 id="screen-more-title">Screen</h2>
          <button id="screen-more-close" className="settings-close" aria-label="Close" onClick={onClose}>
            <X size={20} />
          </button>
        </div>

        <section className="settings-section">
          <h3>Shortcuts</h3>
          <div className="screen-shortcuts">
            {SHORTCUTS.map((s) => (
              <button key={s.key} id={`screen-sc-${s.key.replaceAll("+", "-")}`} className="keybar-key"
                onClick={() => { hapticTap(); onKey(s.key); onClose(); }}>
                {s.label}
              </button>
            ))}
          </div>
        </section>

        <section className="settings-section">
          <h3>Files</h3>
          <FileTransfer />
        </section>

        <section className="settings-section">
          <h3>Sound</h3>
          <Toggle id="screen-sound" label="Play the PC's sound here"
            hint="While this tab is open. An iPhone's mute switch silences it."
            checked={screenSound} onChange={(on) => { hapticTap(); settingsStore.set({ screenSound: on }); }} />
        </section>

        <section className="settings-section">
          <h3>View</h3>
          <div className="settings-slider-row">
            <button id="btn-zoom-out" className="settings-step-btn" aria-label="Zoom out"
              disabled={zoom <= 1} onClick={() => onZoom(zoom - 0.5)}>
              <Minus size={16} />
            </button>
            <input id="screen-zoom-slider" type="range" className="settings-slider" aria-label="Zoom"
              min={1} max={maxZoom} step={0.1} value={zoom} onChange={(e) => onZoom(Number(e.target.value))} />
            <button id="btn-zoom-in" className="settings-step-btn" aria-label="Zoom in"
              disabled={zoom >= maxZoom} onClick={() => onZoom(zoom + 0.5)}>
              <Plus size={16} />
            </button>
          </div>
          <button id="btn-pip" className="keybar-key screen-pip-toggle" aria-pressed={pip}
            onClick={() => { hapticTap(); onPip(); onClose(); }}>
            <PictureInPicture size={16} /> {pip ? "Back to full view" : "Small floating view"}
          </button>
          <p id="screen-picture-kind" className="settings-hint">
            {video ? "Picture: live video." : "Picture: separate images. Live video isn't available right now."}
          </p>
        </section>

        <section className="settings-section">
          <h3>Gestures</h3>
          <GestureList mode={mode} />
        </section>
      </div>
    </div>
  );
}
