/** Sticky modifier keys: tap once for the next key only, tap twice to hold until tapped again. */

export type Mod = "ctrl" | "alt" | "shift" | "win";
export type ModState = "off" | "once" | "locked";
export type ModMap = Record<Mod, ModState>;

export const MOD_ORDER: Mod[] = ["ctrl", "alt", "shift", "win"];
export const NO_MODS: ModMap = { ctrl: "off", alt: "off", shift: "off", win: "off" };

export function nextModState(state: ModState): ModState {
  if (state === "off") return "once";
  if (state === "once") return "locked";
  return "off";
}

/**
 * Prefix the one-shot modifiers to a key combo. Locked modifiers are left out because the
 * PC is already holding them down.
 */
export function composeKey(key: string, mods: ModMap): string {
  const parts = key.split("+");
  const extra = MOD_ORDER.filter((m) => mods[m] === "once" && !parts.includes(m));
  return [...extra, key].join("+");
}

export function clearOnce(mods: ModMap): ModMap {
  const next = { ...mods };
  for (const m of MOD_ORDER) if (next[m] === "once") next[m] = "off";
  return next;
}

export function hasActiveMods(mods: ModMap): boolean {
  return MOD_ORDER.some((m) => mods[m] !== "off");
}

export function lockedMods(mods: ModMap): Mod[] {
  return MOD_ORDER.filter((m) => mods[m] === "locked");
}

/** Messages that keep the PC's physical key state in sync with a modifier's new state. */
export function modifierCommands(
  mod: Mod,
  from: ModState,
  to: ModState,
): { type: "key_down" | "key_up"; key: Mod }[] {
  if (from !== "locked" && to === "locked") return [{ type: "key_down", key: mod }];
  if (from === "locked" && to !== "locked") return [{ type: "key_up", key: mod }];
  return [];
}
