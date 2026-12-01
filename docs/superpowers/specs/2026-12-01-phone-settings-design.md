# Phone settings — design

Approved 2026-12-01.

## Intent

Pointer sensitivity is hard-coded (1.8×), so it can't suit every phone, hand or monitor. The
user asked for a way to raise and lower it, plus whatever else should be adjustable.

## Goals

A **Settings sheet** opened from a ⚙ button in the phone header. Settings are saved on the
phone (localStorage), apply instantly, and every default equals today's behaviour.

| Setting | Control | Range | Default (= today) |
|---|---|---|---|
| Pointer speed | slider with − / + | 0.5×–5× | 1.8× |
| Acceleration | toggle | — | off |
| Tap to click (Mouse tab) | toggle | — | on |
| Scroll speed | slider with − / + | 0.25×–4× | 1× |
| Natural scrolling | toggle | — | on |
| Screen quality | Saver / Balanced / Sharp | — | Balanced |
| Vibration / click sounds | toggle | — | on |
| Reset to defaults | button | — | — |

- The ⚙ button replaces the header haptics icon; its iPhone click-sound toggle becomes the
  "Vibration / click sounds" setting, and a phone that had muted it stays muted.
- Screen quality is the only setting the PC needs to know: it is sent with
  `start_screen_stream`, and changing it restarts the stream.

## Non-goals

- Keeping the phone screen awake: the Wake Lock API needs HTTPS; this local page is HTTP.
- New touchpad gestures (two-finger tap, tap-and-drag).
- Syncing settings between phones or storing them on the PC.

## Approaches

1. **Settings sheet behind a header button** — chosen: one place for everything, the panels
   stay uncluttered, and it grows easily.
2. Inline controls on each panel (speed chip on the touchpad, quality on the Screen tab) —
   quicker to reach, but crowds small screens and scatters settings.
3. Settings stored on the PC and shared by all phones — rejected: phones differ in size and
   feel, and it needs protocol and storage work on the PC for no gain.

## Left to the builder

- The acceleration curve: precise for slow movement, faster for quick flicks.
- Quality presets (frame width and JPEG quality); Balanced stays 960 px at quality 50.
