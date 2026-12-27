import { useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Delete, Lock } from "lucide-react";
import { ws } from "../../ws";
import { hapticMedium, hapticTap } from "../../haptics";
import { MOD_ORDER, hasActiveMods, type Mod, type ModMap } from "../../lib/modifiers";
import { diffTyped } from "../../lib/typing";

const MOD_LABELS: Record<Mod, string> = { ctrl: "Ctrl", alt: "Alt", shift: "Shift", win: "Win" };

const KEYS: { key: string; label: string; content?: ReactNode }[] = [
  { key: "escape", label: "Esc" },
  { key: "tab", label: "Tab" },
  { key: "left", label: "Left", content: <ArrowLeft size={18} /> },
  { key: "up", label: "Up", content: <ArrowUp size={18} /> },
  { key: "down", label: "Down", content: <ArrowDown size={18} /> },
  { key: "right", label: "Right", content: <ArrowRight size={18} /> },
  { key: "backspace", label: "Backspace", content: <Delete size={18} /> },
  { key: "delete", label: "Del" },
  { key: "home", label: "Home" },
  { key: "end", label: "End" },
  { key: "pageup", label: "PgUp" },
  { key: "pagedown", label: "PgDn" },
  ...Array.from({ length: 12 }, (_, i) => ({ key: `f${i + 1}`, label: `F${i + 1}` })),
];

const REPEAT_DELAY_MS = 400;
const REPEAT_EVERY_MS = 60;

/** Taps once, repeats while held. Sends on click, so swiping the row to scroll sends nothing. */
function RepeatKey({ id, label, onPress, children }: {
  id: string;
  label: string;
  onPress: () => void;
  children: ReactNode;
}) {
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const repeated = useRef(false);
  const press = useRef(onPress);
  useEffect(() => {
    press.current = onPress;
  }, [onPress]);
  useEffect(() => () => clearTimeout(timer.current), []);

  const repeat = () => {
    repeated.current = true;
    press.current();
    timer.current = setTimeout(repeat, REPEAT_EVERY_MS);
  };
  const stop = () => clearTimeout(timer.current);

  return (
    <button id={id} className="keybar-key" aria-label={label}
      onPointerDown={() => {
        repeated.current = false;
        stop();
        timer.current = setTimeout(repeat, REPEAT_DELAY_MS);
      }}
      onPointerUp={stop} onPointerCancel={stop} onPointerLeave={stop}
      onContextMenu={(e) => e.preventDefault()}
      onClick={() => { if (!repeated.current) onPress(); }}>
      {children}
    </button>
  );
}

/** Typing on the PC without leaving the Screen tab: a text field plus the keys phones lack. */
export default function KeyBar({ mods, onModifier, onKey }: {
  mods: ModMap;
  onModifier: (mod: Mod) => void;
  /** Send a key with the active modifiers. */
  onKey: (key: string) => void;
}) {
  const [text, setText] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => inputRef.current?.focus(), []);

  const change = (next: string) => {
    const { backspaces, added } = diffTyped(text, next);
    // With a modifier active, a typed character is a shortcut (Ctrl+C), not text to insert.
    if (hasActiveMods(mods) && backspaces === 0 && Array.from(added).length === 1) {
      onKey(added);
      return; // keep the field unchanged
    }
    for (let i = 0; i < backspaces; i++) ws.send({ type: "key_press", key: "backspace" });
    if (added) ws.send({ type: "text", text: added });
    setText(next);
  };

  return (
    // Keeps the field focused (and the phone's keyboard open) while tapping keys.
    <div className="keybar" onMouseDown={(e) => { if (e.target !== inputRef.current) e.preventDefault(); }}>
      <div className="keybar-keys">
        {MOD_ORDER.map((m) => (
          <button key={m} id={`screen-mod-${m}`} className={`keybar-key mod-${mods[m]}`}
            aria-pressed={mods[m] !== "off"} onClick={() => { hapticMedium(); onModifier(m); }}>
            {MOD_LABELS[m]}
            {mods[m] === "locked" && <Lock size={11} />}
          </button>
        ))}
        {KEYS.map(({ key, label, content }) => (
          <RepeatKey key={key} id={`screen-key-${key}`} label={label} onPress={() => { hapticTap(); onKey(key); }}>
            {content ?? label}
          </RepeatKey>
        ))}
      </div>
      <input ref={inputRef} id="screen-type" className="keybar-input" type="text" value={text}
        placeholder="Type on your PC…" autoCapitalize="off" autoComplete="off" enterKeyHint="enter"
        onChange={(e) => change(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Backspace" && text === "") {
            onKey("backspace");
          } else if (e.key === "Enter") {
            onKey("enter");
            setText("");
          }
        }} />
    </div>
  );
}
