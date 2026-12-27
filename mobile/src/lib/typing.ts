/** Turning text fields and physical keyboards into key commands for the PC. */

/**
 * What to do on the PC when a text field changes from `prev` to `next` (typing, autocorrect,
 * swipe typing): delete `backspaces` characters, then type `added`.
 */
export function diffTyped(prev: string, next: string): { backspaces: number; added: string } {
  // Whole characters, so an emoji (two UTF-16 units) takes one backspace.
  const [a, b] = [Array.from(prev), Array.from(next)];
  let same = 0;
  while (same < a.length && same < b.length && a[same] === b[same]) same++;
  return { backspaces: a.length - same, added: b.slice(same).join("") };
}

const NAMED_KEYS: Record<string, string> = {
  Enter: "enter", Backspace: "backspace", Tab: "tab", Escape: "escape", Delete: "delete",
  Home: "home", End: "end", PageUp: "pageup", PageDown: "pagedown", Insert: "insert",
  ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", CapsLock: "capslock",
};

export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  /** AltGr types characters (@, €...) but also reports Ctrl+Alt on Windows. */
  altGraph?: boolean;
}

/** The command for a key pressed on a real keyboard, or null if it isn't one we pass on. */
export function physicalKeyCommand(e: KeyLike): object | null {
  const printable = Array.from(e.key).length === 1;
  if (printable && (e.altGraph || !(e.ctrlKey || e.altKey || e.metaKey))) {
    return { type: "text", text: e.key };
  }
  const named = NAMED_KEYS[e.key] ?? (/^F([1-9]|1[0-2])$/.test(e.key) ? e.key.toLowerCase() : null);
  const key = named ?? (printable ? (e.key === " " ? "space" : e.key.toLowerCase()) : null);
  if (!key) return null;
  const mods = [e.ctrlKey && "ctrl", e.altKey && "alt", e.shiftKey && "shift", e.metaKey && "win"].filter(Boolean);
  return { type: "key_press", key: [...mods, key].join("+") };
}
