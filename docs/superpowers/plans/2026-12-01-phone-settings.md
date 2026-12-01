# Phone Settings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A per-phone Settings sheet (pointer speed, acceleration, tap to click, scroll speed, natural scrolling, screen quality, feedback) that applies instantly.

**Architecture:** A small settings store in the phone app (validated, saved to localStorage, subscribable) is read directly by touch handlers and through a React hook by the UI. Pointer/scroll maths live in pure functions. Screen quality is the one setting sent to the PC, as a `quality` field on `start_screen_stream`.

**Tech Stack:** React 19 + TypeScript (phone), Node's built-in test runner (`npm test` in `mobile/`), Rust (`cargo test` in `src-tauri/`).

**Spec:** `docs/superpowers/specs/2026-12-01-phone-settings-design.md`

## Global Constraints

- Every default equals today's behaviour: pointer speed 1.8×, acceleration off, tap to click on, scroll speed 1×, natural scrolling on, quality Balanced (960 px, JPEG 50), feedback on.
- Ranges: pointer speed 0.5×–5× (step 0.1); scroll speed 0.25×–4× (step 0.25).
- Saved per phone in localStorage; a phone that had muted click sounds (`mr_haptic_audio` = `off`) starts with feedback off.
- Must work on iPhone Safari; no new dependencies.
- Commits happen only when the user asks.

## Review Focus

- Corrupt or hand-edited saved settings (`"pointerSpeed":"fast"`, `999`, invalid JSON) → falls back to defaults / clamps; never breaks the app. Test: Task 1.
- Storage that throws (Safari private mode) → settings still work for the session. Test: Task 1.
- − / + at the limits and float drift (1.8 + 0.1) → stays on the step grid and inside the range. Test: Task 1.
- Very fast flicks with acceleration on → gain capped, no cursor teleporting. Test: Task 2.
- Changing quality while the Screen tab is open → the stream restarts once with the new size; frames of the old stream are dropped. Test: Task 3 (server plumbing) + Task 5 check.

---

### Task 1: Settings model and store

**Files:**
- Create: `mobile/src/lib/settings.ts`, `mobile/src/lib/settings.test.ts`, `mobile/src/lib/useSettings.ts`

**Interfaces:**
- Produces: `type StreamQuality = "saver" | "balanced" | "sharp"`; `interface Settings { pointerSpeed: number; acceleration: boolean; tapToClick: boolean; scrollSpeed: number; naturalScroll: boolean; streamQuality: StreamQuality; feedback: boolean }`; `DEFAULT_SETTINGS`; `LIMITS: { pointerSpeed: {min,max,step}, scrollSpeed: {min,max,step} }`; `sanitizeSettings(raw: unknown): Settings`; `stepValue(value: number, limit, direction: 1 | -1): number`; `createSettingsStore(storage: StorageLike | null) → { get(): Settings; set(patch: Partial<Settings>): void; reset(): void; subscribe(fn: () => void): () => void }`; `settingsStore` (app instance on localStorage); `useSettings(): Settings` (useSyncExternalStore, in `useSettings.ts` so the store stays React-free for tests).

- [ ] **Step 1: Failing tests** — defaults equal the Global Constraints values; `sanitizeSettings` fills missing keys, clamps `pointerSpeed: 999 → 5`, replaces wrong types (`"fast"`, `"ultra"`) with defaults, drops unknown keys; `stepValue(1.8, LIMITS.pointerSpeed, 1) === 1.9` exactly and clamps at both ends; store: `set` persists and notifies subscribers, a reload reads it back, `reset` restores defaults, invalid JSON loads defaults, legacy `mr_haptic_audio=off` → `feedback: false`, a storage whose `setItem` throws still keeps values in memory.
- [ ] **Step 2:** `npm test` → new tests fail (module missing).
- [ ] **Step 3:** Implement. Storage key `mr_settings`.
- [ ] **Step 4:** `npm test` → all pass.

### Task 2: Pointer and scroll maths

**Files:**
- Create: `mobile/src/lib/pointer.ts`, `mobile/src/lib/pointer.test.ts`
- Modify: `mobile/src/lib/scroll.ts`, `mobile/src/lib/scroll.test.ts`

**Interfaces:**
- Produces: `pointerGain(speedPxPerMs: number, s: Pick<Settings, "pointerSpeed" | "acceleration">): number`; `twoFingerScrollUnits(prevY, currY, opts?: { speed?: number; natural?: boolean })` (defaults keep today's result).

- [ ] **Step 1: Failing tests** — acceleration off: gain equals `pointerSpeed` at any speed; on: `v = 1 px/ms` gives `pointerSpeed`, slow (`0.25`) gives less, fast gives more but never above `2.5 × pointerSpeed`; scroll: `speed: 2` doubles the units, `natural: false` flips the sign, no options = existing behaviour.
- [ ] **Step 2:** `npm test` → fail.
- [ ] **Step 3:** Implement. Curve (builder's call per spec): `factor = clamp(0.6 + 0.4·v, 0.6, 2.5)`.
- [ ] **Step 4:** `npm test` → pass.

### Task 3: Stream quality on the PC

**Files:**
- Modify: `src-tauri/src/screen_stream.rs`, `src-tauri/src/input_handler.rs` (StartScreenStream), `src-tauri/src/ws_server.rs`

**Interfaces:**
- Produces: `enum StreamQuality { Saver, Balanced (default), Sharp }` (serde snake_case) with `max_width()` = 640 / 960 / 1600 and `jpeg_quality()` = 40 / 50 / 70; `StartScreenStream { monitor_index, #[serde(default)] quality: StreamQuality }`; `CaptureStream.quality` and `FrameLoop.quality` replace the `MAX_WIDTH` / `JPEG_QUALITY` constants.

- [ ] **Step 1: Failing tests** — `{"type":"start_screen_stream","quality":"sharp"}` parses to Sharp, missing quality → Balanced; Balanced is (960, 50); `stream_frames` with a 1920×1080 fake screen sends 640-px-wide JPEGs for Saver and 1600 for Sharp.
- [ ] **Step 2:** `cargo test --lib` → fail.
- [ ] **Step 3:** Implement and pass `quality` from the command through `CaptureStream` to `FrameLoop`.
- [ ] **Step 4:** `cargo test --lib` → pass, no warnings.

### Task 4: Settings sheet and header button

**Files:**
- Create: `mobile/src/SettingsSheet.tsx`
- Modify: `mobile/src/App.tsx` (⚙ replaces the haptics button), `mobile/src/haptics.ts` (feedback gated on `settingsStore.get().feedback`; drop `getHapticAudio`/`setHapticAudio`), `mobile/src/index.css`

**Interfaces:**
- Consumes: `useSettings`, `settingsStore`, `LIMITS`, `stepValue` (Task 1).
- Produces: `<SettingsSheet onClose={() => void} />`; button `#btn-settings`; controls `#set-pointer-speed`, `#set-pointer-minus`, `#set-pointer-plus`, `#set-acceleration`, `#set-tap-to-click`, `#set-scroll-speed`, `#set-natural-scroll`, `#set-quality-<value>`, `#set-feedback`, `#set-reset`.

- [ ] **Step 1:** Build the sheet per the spec's layout (sections Touchpad / Scrolling / Screen tab / Feedback, value labels like `1.8×`, Reset to defaults).
- [ ] **Step 2:** `npx tsc -b`, `npm test`, `npx eslint .` → no new problems.

### Task 5: Apply settings and verify end to end

**Files:**
- Modify: `mobile/src/panels/TouchpadPanel.tsx` (pointer gain with velocity from `e.timeStamp`, tap to click, scroll speed / natural), `mobile/src/panels/ScreenPanel.tsx` (send `quality`; restart the stream when it changes), `README.md` (Settings in Features)

**Interfaces:**
- Consumes: `settingsStore.get()` in touch handlers (no re-renders), `useSettings().streamQuality`, `pointerGain`, `twoFingerScrollUnits` (Tasks 1–3).

- [ ] **Step 1:** Wire the settings in.
- [ ] **Step 2:** All checks: `cargo test --lib`, `npm test`, `npx tsc -b`, `npx eslint .`, `npm run build`.
- [ ] **Step 3:** Live in headless Edge against the dev app: open Settings, press + on pointer speed, reload → value kept; switch quality to Sharp on the Screen tab → canvas becomes 1600 px wide; screenshot the sheet.
