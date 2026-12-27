import { test } from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_SETTINGS,
  LIMITS,
  createSettingsStore,
  sanitizeSettings,
  stepValue,
  type StorageLike,
} from "./settings.ts";

/** In-memory stand-in for localStorage. */
function memoryStorage(initial: Record<string, string> = {}): StorageLike & { data: Record<string, string> } {
  const data = { ...initial };
  return {
    data,
    getItem: (k) => (k in data ? data[k] : null),
    setItem: (k, v) => {
      data[k] = v;
    },
  };
}

test("defaults keep the original behaviour", () => {
  assert.deepEqual(DEFAULT_SETTINGS, {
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
  });
});

test("sanitize accepts only known pointer modes", () => {
  assert.equal(sanitizeSettings({ screenPointer: "trackpad" }).screenPointer, "trackpad");
  assert.equal(sanitizeSettings({ screenPointer: "laser" }).screenPointer, "touch");
});

test("sanitize fills in missing settings", () => {
  assert.deepEqual(sanitizeSettings({ pointerSpeed: 3 }), { ...DEFAULT_SETTINGS, pointerSpeed: 3 });
  assert.deepEqual(sanitizeSettings(null), DEFAULT_SETTINGS);
  assert.deepEqual(sanitizeSettings("nonsense"), DEFAULT_SETTINGS);
});

test("sanitize clamps numbers into range", () => {
  assert.equal(sanitizeSettings({ pointerSpeed: 999 }).pointerSpeed, LIMITS.pointerSpeed.max);
  assert.equal(sanitizeSettings({ pointerSpeed: -1 }).pointerSpeed, LIMITS.pointerSpeed.min);
  assert.equal(sanitizeSettings({ scrollSpeed: 50 }).scrollSpeed, LIMITS.scrollSpeed.max);
});

test("sanitize replaces values of the wrong type with defaults", () => {
  const s = sanitizeSettings({ pointerSpeed: "fast", tapToClick: "yes", streamQuality: "ultra", scrollSpeed: NaN });
  assert.equal(s.pointerSpeed, DEFAULT_SETTINGS.pointerSpeed);
  assert.equal(s.tapToClick, DEFAULT_SETTINGS.tapToClick);
  assert.equal(s.streamQuality, DEFAULT_SETTINGS.streamQuality);
  assert.equal(s.scrollSpeed, DEFAULT_SETTINGS.scrollSpeed);
});

test("sanitize drops unknown keys", () => {
  assert.deepEqual(Object.keys(sanitizeSettings({ extra: 1 })).sort(), Object.keys(DEFAULT_SETTINGS).sort());
});

test("stepValue moves by one step without float drift", () => {
  assert.equal(stepValue(1.8, LIMITS.pointerSpeed, 1), 1.9);
  assert.equal(stepValue(1.8, LIMITS.pointerSpeed, -1), 1.7);
  assert.equal(stepValue(0.75, LIMITS.scrollSpeed, 1), 1);
});

test("stepValue stops at the limits", () => {
  assert.equal(stepValue(LIMITS.pointerSpeed.max, LIMITS.pointerSpeed, 1), LIMITS.pointerSpeed.max);
  assert.equal(stepValue(LIMITS.pointerSpeed.min, LIMITS.pointerSpeed, -1), LIMITS.pointerSpeed.min);
});

test("the ranges are the ones in the design", () => {
  assert.deepEqual(LIMITS.pointerSpeed, { min: 0.5, max: 5, step: 0.1 });
  assert.deepEqual(LIMITS.scrollSpeed, { min: 0.25, max: 4, step: 0.25 });
});

test("store saves changes, notifies subscribers, and survives a reload", () => {
  const storage = memoryStorage();
  const store = createSettingsStore(storage);
  let notified = 0;
  store.subscribe(() => notified++);
  store.set({ pointerSpeed: 2.5, naturalScroll: false });
  assert.equal(notified, 1);
  assert.equal(store.get().pointerSpeed, 2.5);
  const reloaded = createSettingsStore(storage);
  assert.equal(reloaded.get().pointerSpeed, 2.5);
  assert.equal(reloaded.get().naturalScroll, false);
});

test("store set clamps values like a load would", () => {
  const store = createSettingsStore(memoryStorage());
  store.set({ pointerSpeed: 100 });
  assert.equal(store.get().pointerSpeed, LIMITS.pointerSpeed.max);
});

test("unsubscribed listeners are not called", () => {
  const store = createSettingsStore(memoryStorage());
  let notified = 0;
  const unsubscribe = store.subscribe(() => notified++);
  unsubscribe();
  store.set({ acceleration: true });
  assert.equal(notified, 0);
});

test("reset restores the defaults and saves them", () => {
  const storage = memoryStorage();
  const store = createSettingsStore(storage);
  store.set({ pointerSpeed: 4, feedback: false });
  store.reset();
  assert.deepEqual(store.get(), DEFAULT_SETTINGS);
  assert.deepEqual(createSettingsStore(storage).get(), DEFAULT_SETTINGS);
});

test("corrupt saved settings load as defaults", () => {
  const store = createSettingsStore(memoryStorage({ mr_settings: "{not json" }));
  assert.deepEqual(store.get(), DEFAULT_SETTINGS);
});

test("a phone that muted click sounds before settings existed stays muted", () => {
  const store = createSettingsStore(memoryStorage({ mr_haptic_audio: "off" }));
  assert.equal(store.get().feedback, false);
});

test("saved settings win over the old click-sound preference", () => {
  const store = createSettingsStore(
    memoryStorage({ mr_haptic_audio: "off", mr_settings: JSON.stringify({ feedback: true }) }),
  );
  assert.equal(store.get().feedback, true);
});

test("settings still work when storage refuses writes (Safari private mode)", () => {
  const throwing: StorageLike = {
    getItem: () => null,
    setItem: () => {
      throw new Error("QuotaExceededError");
    },
  };
  const store = createSettingsStore(throwing);
  store.set({ pointerSpeed: 3 });
  assert.equal(store.get().pointerSpeed, 3);
});

test("settings work with no storage at all", () => {
  const store = createSettingsStore(null);
  store.set({ tapToClick: false });
  assert.equal(store.get().tapToClick, false);
});
