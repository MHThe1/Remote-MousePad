/** Per-phone settings, saved in this browser. Every default matches the app's original behaviour. */

export type StreamQuality = "saver" | "balanced" | "sharp";
export const STREAM_QUALITIES: StreamQuality[] = ["saver", "balanced", "sharp"];

/** Screen tab: act where the finger is, or move the PC's pointer like a laptop touchpad. */
export type ScreenPointer = "touch" | "trackpad";

export interface Settings {
  /** Cursor distance per finger distance on the touchpad. */
  pointerSpeed: number;
  /** Slow movements become more precise, fast flicks travel further. */
  acceleration: boolean;
  /** A quick tap on the touchpad is a left click. */
  tapToClick: boolean;
  /** Multiplier for two-finger scrolling. */
  scrollSpeed: number;
  /** Content follows the fingers (like a phone) instead of the scrollbar. */
  naturalScroll: boolean;
  /** Screen tab frame size and JPEG quality; the PC applies it. */
  streamQuality: StreamQuality;
  screenPointer: ScreenPointer;
  /** Show the mouse buttons below the Screen tab's picture. */
  screenButtons: boolean;
  /** Play the PC's sound on this phone while the Screen tab is open. */
  screenSound: boolean;
  /** Vibration on Android, click sounds on iPhone. */
  feedback: boolean;
}

export const DEFAULT_SETTINGS: Settings = {
  pointerSpeed: 1.8,
  acceleration: false,
  tapToClick: true,
  scrollSpeed: 1,
  naturalScroll: true,
  streamQuality: "balanced",
  screenPointer: "touch",
  screenButtons: true,
  screenSound: false,
  feedback: true,
};

export interface Limit {
  min: number;
  max: number;
  step: number;
}

export const LIMITS = {
  pointerSpeed: { min: 0.5, max: 5, step: 0.1 },
  scrollSpeed: { min: 0.25, max: 4, step: 0.25 },
} satisfies Record<string, Limit>;

const clamp = (value: number, limit: Limit) => Math.min(limit.max, Math.max(limit.min, value));

function numberSetting(raw: unknown, fallback: number, limit: Limit): number {
  return typeof raw === "number" && Number.isFinite(raw) ? clamp(raw, limit) : fallback;
}

function boolSetting(raw: unknown, fallback: boolean): boolean {
  return typeof raw === "boolean" ? raw : fallback;
}

/** Turn anything (saved JSON, a patch) into valid settings: defaults for missing or wrong values. */
export function sanitizeSettings(raw: unknown): Settings {
  const r = (raw !== null && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const d = DEFAULT_SETTINGS;
  return {
    pointerSpeed: numberSetting(r.pointerSpeed, d.pointerSpeed, LIMITS.pointerSpeed),
    acceleration: boolSetting(r.acceleration, d.acceleration),
    tapToClick: boolSetting(r.tapToClick, d.tapToClick),
    scrollSpeed: numberSetting(r.scrollSpeed, d.scrollSpeed, LIMITS.scrollSpeed),
    naturalScroll: boolSetting(r.naturalScroll, d.naturalScroll),
    streamQuality: STREAM_QUALITIES.includes(r.streamQuality as StreamQuality)
      ? (r.streamQuality as StreamQuality)
      : d.streamQuality,
    screenPointer: r.screenPointer === "touch" || r.screenPointer === "trackpad" ? r.screenPointer : d.screenPointer,
    screenButtons: boolSetting(r.screenButtons, d.screenButtons),
    screenSound: boolSetting(r.screenSound, d.screenSound),
    feedback: boolSetting(r.feedback, d.feedback),
  };
}

/** One − / + press: snap to the step grid, move one step, stay in range, no float drift. */
export function stepValue(value: number, limit: Limit, direction: 1 | -1): number {
  const steps = Math.round(value / limit.step) + direction;
  return Number(clamp(steps * limit.step, limit).toFixed(4));
}

/* ── Store ──────────────────────────────────────────────────── */

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const STORAGE_KEY = "mr_settings";
/** Before settings existed, iPhones could mute click sounds with a header button. */
const LEGACY_CLICK_SOUND_KEY = "mr_haptic_audio";

function read(storage: StorageLike | null, key: string): string | null {
  try {
    return storage?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function load(storage: StorageLike | null): Settings {
  const saved = read(storage, STORAGE_KEY);
  if (saved !== null) {
    try {
      return sanitizeSettings(JSON.parse(saved));
    } catch {
      return { ...DEFAULT_SETTINGS };
    }
  }
  return { ...DEFAULT_SETTINGS, feedback: read(storage, LEGACY_CLICK_SOUND_KEY) !== "off" };
}

export function createSettingsStore(storage: StorageLike | null) {
  let current = load(storage);
  const listeners = new Set<() => void>();

  const commit = (next: Settings) => {
    current = next;
    try {
      storage?.setItem(STORAGE_KEY, JSON.stringify(next));
    } catch {
      // Storage full or blocked (Safari private mode): keep the change for this session.
    }
    listeners.forEach((listener) => listener());
  };

  return {
    /** Same object until something changes (useSyncExternalStore relies on this). */
    get: (): Settings => current,
    set: (patch: Partial<Settings>) => commit(sanitizeSettings({ ...current, ...patch })),
    reset: () => commit({ ...DEFAULT_SETTINGS }),
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

export type SettingsStore = ReturnType<typeof createSettingsStore>;

function browserStorage(): StorageLike | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null; // access denied
  }
}

/** The app's settings. Touch handlers read `settingsStore.get()`; components use `useSettings()`. */
export const settingsStore = createSettingsStore(browserStorage());
