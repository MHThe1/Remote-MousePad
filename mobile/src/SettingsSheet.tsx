import { Minus, Plus, RotateCcw, X } from "lucide-react";
import { useSettings } from "./lib/useSettings";
import { LIMITS, settingsStore, stepValue, type Limit, type Settings, type StreamQuality } from "./lib/settings";
import { canVibrate, hapticTap, hapticTest } from "./haptics";

const QUALITY_OPTIONS: { value: StreamQuality; label: string; hint: string }[] = [
  { value: "saver", label: "Saver", hint: "Less Wi-Fi data, softer picture." },
  { value: "balanced", label: "Balanced", hint: "Good for most Wi-Fi." },
  { value: "sharp", label: "Sharp", hint: "Text stays readable when you zoom in. Uses more Wi-Fi data." },
];

const formatMultiplier = (value: number) => `${Number(value.toFixed(2))}×`;

const update = (patch: Partial<Settings>) => settingsStore.set(patch);

/** A slider with − / + buttons for fine steps. */
function SpeedControl({ id, minusId, plusId, label, value, limit, onChange }: {
  id: string;
  minusId: string;
  plusId: string;
  label: string;
  value: number;
  limit: Limit;
  onChange: (value: number) => void;
}) {
  const step = (direction: 1 | -1) => {
    hapticTap();
    onChange(stepValue(value, limit, direction));
  };
  return (
    <div className="settings-row settings-row-column">
      <div className="settings-row-head">
        <label htmlFor={id} className="settings-label">{label}</label>
        <span className="settings-value">{formatMultiplier(value)}</span>
      </div>
      <div className="settings-slider-row">
        <button id={minusId} className="settings-step-btn" aria-label={`Lower ${label.toLowerCase()}`}
          disabled={value <= limit.min} onClick={() => step(-1)}>
          <Minus size={16} />
        </button>
        <input id={id} type="range" className="settings-slider"
          min={limit.min} max={limit.max} step={limit.step} value={value}
          onChange={(e) => onChange(Number(e.target.value))} />
        <button id={plusId} className="settings-step-btn" aria-label={`Raise ${label.toLowerCase()}`}
          disabled={value >= limit.max} onClick={() => step(1)}>
          <Plus size={16} />
        </button>
      </div>
    </div>
  );
}

export function Toggle({ id, label, hint, checked, onChange }: {
  id: string;
  label: string;
  hint: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="settings-row" htmlFor={id}>
      <span className="settings-text">
        <span className="settings-label">{label}</span>
        <span className="settings-hint">{hint}</span>
      </span>
      <input id={id} type="checkbox" role="switch" className="settings-switch"
        checked={checked} onChange={(e) => onChange(e.target.checked)} />
    </label>
  );
}

/** Per-phone settings; every change is saved and applied immediately. */
export default function SettingsSheet({ onClose }: { onClose: () => void }) {
  const s = useSettings();
  const qualityHint = QUALITY_OPTIONS.find((o) => o.value === s.streamQuality)?.hint;

  return (
    <div className="settings-overlay" onClick={onClose}>
      <div className="settings-sheet" role="dialog" aria-modal="true" aria-labelledby="settings-title"
        onClick={(e) => e.stopPropagation()}>
        <div className="settings-header">
          <h2 id="settings-title">Settings</h2>
          <button id="set-close" className="settings-close" aria-label="Close settings" onClick={onClose}>
            <X size={20} />
          </button>
        </div>

        <section className="settings-section">
          <h3>Touchpad</h3>
          <SpeedControl id="set-pointer-speed" minusId="set-pointer-minus" plusId="set-pointer-plus"
            label="Pointer speed" value={s.pointerSpeed} limit={LIMITS.pointerSpeed}
            onChange={(pointerSpeed) => update({ pointerSpeed })} />
          <Toggle id="set-acceleration" label="Acceleration"
            hint="Slow moves are more precise, fast flicks go further."
            checked={s.acceleration} onChange={(acceleration) => update({ acceleration })} />
          <Toggle id="set-tap-to-click" label="Tap to click"
            hint="A quick tap on the touchpad is a left click."
            checked={s.tapToClick} onChange={(tapToClick) => update({ tapToClick })} />
        </section>

        <section className="settings-section">
          <h3>Scrolling</h3>
          <SpeedControl id="set-scroll-speed" minusId="set-scroll-minus" plusId="set-scroll-plus"
            label="Scroll speed" value={s.scrollSpeed} limit={LIMITS.scrollSpeed}
            onChange={(scrollSpeed) => update({ scrollSpeed })} />
          <Toggle id="set-natural-scroll" label="Natural scrolling"
            hint="Content follows your fingers, like on a phone."
            checked={s.naturalScroll} onChange={(naturalScroll) => update({ naturalScroll })} />
        </section>

        <section className="settings-section">
          <h3>Screen tab</h3>
          <div className="settings-segmented" role="radiogroup" aria-label="Screen quality">
            {QUALITY_OPTIONS.map((o) => (
              <button key={o.value} id={`set-quality-${o.value}`} role="radio"
                aria-checked={s.streamQuality === o.value}
                className={`settings-segment ${s.streamQuality === o.value ? "active" : ""}`}
                onClick={() => { hapticTap(); update({ streamQuality: o.value }); }}>
                {o.label}
              </button>
            ))}
          </div>
          <p className="settings-hint settings-quality-hint">{qualityHint}</p>
        </section>

        <section className="settings-section">
          <h3>Feedback</h3>
          <Toggle id="set-feedback" label={canVibrate ? "Vibration" : "Click sounds"}
            hint={canVibrate ? "Vibrate on taps and key presses." : "Play a soft click on taps and key presses."}
            checked={s.feedback}
            onChange={(feedback) => { update({ feedback }); if (feedback) hapticTest(); }} />
        </section>

        <button id="set-reset" className="settings-reset" onClick={() => { settingsStore.reset(); hapticTap(); }}>
          <RotateCcw size={16} /> Reset to defaults
        </button>
      </div>
    </div>
  );
}
