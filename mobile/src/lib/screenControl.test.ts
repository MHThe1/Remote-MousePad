import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { ScreenController, type Feedback } from "./screenControl.ts";
import { DEFAULT_SETTINGS, type Settings } from "./settings.ts";
import type { Mod } from "./modifiers.ts";

type Msg = { type: string; [key: string]: unknown };

let sent: Msg[];
let feedback: Feedback[];
let settings: Settings;
let mods: Mod[];
let clock: number;
let c: ScreenController;

/** A 1920x1080 PC in a 480x270 box: 1 CSS px = 4 PC px. */
beforeEach(() => {
  sent = [];
  feedback = [];
  settings = { ...DEFAULT_SETTINGS };
  mods = [];
  clock = 10_000;
  c = new ScreenController({
    send: (m) => sent.push(m as Msg),
    settings: () => settings,
    takeModifiers: () => mods.splice(0),
    feedback: (kind) => feedback.push(kind),
    changed: () => {},
    now: () => clock,
  });
  c.resize({ w: 480, h: 270 });
});

/** Compact log: "move 40,80", "down left", "scroll 0,48"... */
const log = () => sent.map((m) => {
  switch (m.type) {
    case "mouse_move_abs": return `move ${m.x},${m.y}`;
    case "mouse_down": return `down ${m.button}`;
    case "mouse_up": return `up ${m.button}`;
    case "mouse_click": return `click ${m.button}`;
    case "scroll": return `scroll ${m.dx},${m.dy}`;
    case "key_down": return `+${m.key}`;
    case "key_up": return `-${m.key}`;
    default: return m.type;
  }
});
const tap = (x: number, y: number, fingers = 1, repeat = false) =>
  c.gesture({ type: "tap", x, y, fingers, repeat });

/* ── Touch mode ── */

test("touch: a tap clicks where the finger is", () => {
  tap(10, 20);
  assert.deepEqual(log(), ["move 40,80", "click left"]);
  assert.deepEqual(feedback, ["tap"]);
});

test("touch: a double tap clicks twice on one pixel, without moving in between", () => {
  tap(10, 20);
  tap(10, 20, 1, true);
  assert.deepEqual(log(), ["move 40,80", "click left", "click left"]);
});

test("touch: two-finger tap and hold right-click, three fingers middle-click", () => {
  tap(10, 20, 2);
  c.gesture({ type: "hold", x: 30, y: 20 });
  c.gesture({ type: "holdTap", x: 30, y: 20 });
  tap(50, 20, 3);
  assert.deepEqual(log(), [
    "move 40,80", "click right", "move 120,80", "click right", "move 200,80", "click middle",
  ]);
});

test("touch: a drag presses at its start, follows the finger, then releases", () => {
  c.gesture({ type: "dragStart", x: 10, y: 20 });
  c.gesture({ type: "dragMove", x: 30, y: 20, dx: 20, dy: 0, dt: 16 });
  c.gesture({ type: "dragEnd" });
  assert.deepEqual(log(), ["move 40,80", "down left", "move 120,80", "up left"]);
});

test("touch: swiping the whole screen scrolls the page with the finger", () => {
  c.gesture({ type: "swipeStart", x: 100, y: 100 });
  c.gesture({ type: "swipe", x: 100, y: 90, dx: 0, dy: -10, dt: 16 });
  // 10 px up = 40 PC px = 48 wheel units down.
  assert.deepEqual(log(), ["move 400,400", "scroll 0,48"]);
});

test("scroll direction and speed follow the settings", () => {
  settings.naturalScroll = false;
  settings.scrollSpeed = 2;
  c.gesture({ type: "scroll", dx: 0, dy: -10 });
  assert.deepEqual(log(), ["scroll 0,-96"]);
});

test("touch: swiping a zoomed view pans it and sends nothing", () => {
  c.zoom(4);
  const before = c.view.x;
  c.gesture({ type: "swipeStart", x: 100, y: 100 });
  c.gesture({ type: "swipe", x: 80, y: 100, dx: -20, dy: 0, dt: 16 });
  assert.equal(c.view.x, before - 20);
  assert.deepEqual(log(), []);
});

test("touch: with the on-screen Left button held, one finger drags", () => {
  c.button("left", true);
  c.gesture({ type: "swipeStart", x: 10, y: 20 });
  c.gesture({ type: "swipe", x: 30, y: 20, dx: 20, dy: 0, dt: 16 });
  c.gesture({ type: "swipeEnd", vx: 2, vy: 0 });
  c.button("left", false);
  assert.deepEqual(log(), ["down left", "move 40,80", "move 120,80", "up left"]);
  assert.equal(c.animating, false, "no fling after a drag");
});

test("touch: letting go of the button before the finger doesn't scroll or pan", () => {
  c.button("left", true);
  c.gesture({ type: "swipeStart", x: 10, y: 20 });
  c.gesture({ type: "swipe", x: 30, y: 20, dx: 20, dy: 0, dt: 16 });
  c.button("left", false);
  sent = [];
  c.gesture({ type: "swipe", x: 40, y: 20, dx: 10, dy: 0, dt: 16 });
  c.gesture({ type: "swipeEnd", vx: 2, vy: 0 });
  assert.deepEqual(log(), ["move 160,80"]);
  assert.equal(c.animating, false);
});

test("a slightly slanted swipe scrolls straight; a diagonal one goes both ways", () => {
  c.gesture({ type: "scroll", dx: 3, dy: -10 });
  c.gesture({ type: "scroll", dx: -10, dy: -10 });
  assert.deepEqual(log(), ["scroll 0,48", "scroll 48,48"]);
});

test("touch: a tap while a button is held only moves the pointer", () => {
  c.button("right", true);
  tap(10, 20);
  assert.deepEqual(log(), ["down right", "move 40,80"]);
});

/* ── Trackpad mode ── */

test("trackpad: the pointer moves as far as the finger, from where it was", () => {
  settings.screenPointer = "trackpad";
  c.serverPointer(1000, 500, true);
  c.gesture({ type: "swipeStart", x: 400, y: 10 });
  c.gesture({ type: "swipe", x: 410, y: 5, dx: 10, dy: -5, dt: 16 });
  tap(3, 3);
  assert.deepEqual(log(), ["move 1040,480", "click left"]);
});

test("trackpad: zooming in makes it more precise, and small moves add up", () => {
  settings.screenPointer = "trackpad";
  c.serverPointer(1000, 500, true);
  c.zoom(8); // 1 CSS px = 0.5 PC px
  for (let i = 0; i < 4; i++) c.gesture({ type: "swipe", x: 0, y: 0, dx: 1, dy: 0, dt: 16 });
  assert.deepEqual(log().at(-1), "move 1002,500");
});

test("trackpad: the pointer stops at the screen's edge", () => {
  settings.screenPointer = "trackpad";
  c.serverPointer(1900, 500, true);
  c.gesture({ type: "swipe", x: 0, y: 0, dx: 300, dy: 0, dt: 16 });
  c.gesture({ type: "swipe", x: 0, y: 0, dx: -10, dy: 0, dt: 16 });
  assert.deepEqual(log(), ["move 1919,500", "move 1879,500"]);
});

test("trackpad: a zoomed view follows the pointer", () => {
  settings.screenPointer = "trackpad";
  c.serverPointer(960, 540, true);
  c.zoom(4);
  for (let i = 0; i < 30; i++) c.gesture({ type: "swipe", x: 0, y: 0, dx: 20, dy: 0, dt: 16 });
  const at = c.pointerInBox()!;
  assert.ok(at.x > 0 && at.x < 480, `pointer visible at ${at.x}`);
  assert.ok(Math.abs(at.x - 480 * 0.8) < 1);
});

test("trackpad: without a known pointer it starts in the middle of the view", () => {
  settings.screenPointer = "trackpad";
  c.gesture({ type: "swipe", x: 0, y: 0, dx: 1, dy: 0, dt: 16 });
  assert.deepEqual(log(), ["move 964,540"]);
});

test("trackpad: drags press at the pointer", () => {
  settings.screenPointer = "trackpad";
  c.serverPointer(1000, 500, true);
  c.gesture({ type: "dragStart", x: 9, y: 9 });
  c.gesture({ type: "dragMove", x: 19, y: 9, dx: 10, dy: 0, dt: 16 });
  c.gesture({ type: "dragEnd" });
  assert.deepEqual(log(), ["down left", "move 1040,500", "up left"]);
});

/* ── Shared ── */

test("where the PC says its pointer is counts again once ours has rested", () => {
  tap(10, 20);
  assert.equal(c.serverPointer(5, 5, true), false, "may be from before our move, so ask again later");
  assert.deepEqual(c.pointer, { x: 40, y: 80 });
  clock += 250;
  assert.equal(c.serverPointer(5, 5, true), true);
  assert.deepEqual(c.pointer, { x: 5, y: 5 });
});

test("pinching zooms around the fingers", () => {
  c.gesture({ type: "pinch", x: 240, y: 135, ratio: 2, dx: 0, dy: 0 });
  assert.equal(c.view.zoom, 2);
  assert.equal(c.view.x, -240);
});

test("one-shot modifiers wrap the next click", () => {
  mods = ["ctrl", "shift"];
  tap(10, 20);
  tap(20, 20);
  assert.deepEqual(log(), [
    "move 40,80", "+ctrl", "+shift", "click left", "-shift", "-ctrl", "move 80,80", "click left",
  ]);
});

test("the PC's own pointer reports don't fight a move in progress", () => {
  tap(10, 20);
  c.serverPointer(5, 5, true);
  assert.deepEqual(c.pointer, { x: 40, y: 80 });
  clock += 1000;
  c.serverPointer(5, 5, true);
  assert.deepEqual(c.pointer, { x: 5, y: 5 });
  tap(10, 20); // same spot as before, but the PC moved the pointer since: must be sent again
  assert.deepEqual(log().slice(-2), ["move 40,80", "click left"]);
  clock += 1000;
  c.serverPointer(0, 0, false);
  assert.equal(c.pointer, null);
});

test("a fling keeps scrolling, slows down and stops; a touch stops it at once", () => {
  c.gesture({ type: "swipeEnd", vx: 0, vy: -1 });
  let frames = 0;
  while (c.animating && frames < 1000) {
    c.tick(16);
    frames++;
  }
  assert.ok(frames > 10 && frames < 200, `${frames} frames`);
  const amounts = sent.map((m) => m.dy as number);
  assert.ok(amounts.every((dy) => dy > 0) && amounts[0] > amounts.at(-1)!);
  c.gesture({ type: "swipeEnd", vx: 0, vy: -1 });
  c.gesture({ type: "down" });
  assert.equal(c.animating, false);
});

test("a slow release doesn't fling", () => {
  c.gesture({ type: "swipeEnd", vx: 0, vy: 0.1 });
  assert.equal(c.animating, false);
});

test("dragging to the edge of a zoomed view scrolls the view and keeps dragging", () => {
  c.zoom(4);
  c.gesture({ type: "dragStart", x: 240, y: 135 });
  c.gesture({ type: "dragMove", x: 478, y: 135, dx: 238, dy: 0, dt: 16 });
  assert.equal(c.animating, true);
  const [view, pointer] = [c.view.x, c.pointer!.x];
  c.tick(16);
  assert.ok(c.view.x < view && c.pointer!.x > pointer);
  for (let i = 0; i < 1000 && c.animating; i++) c.tick(16);
  assert.equal(c.animating, false, "stops at the end of the PC's screen");
  c.gesture({ type: "dragEnd" });
  assert.equal(log().at(-1), "up left");
});

test("releaseAll lets go of drags and buttons once", () => {
  c.gesture({ type: "dragStart", x: 10, y: 20 });
  c.button("right", true);
  sent = [];
  c.releaseAll();
  c.releaseAll();
  c.gesture({ type: "dragEnd" });
  assert.deepEqual(log().sort(), ["up left", "up right"]);
});

test("a new monitor size resets the view; the same size keeps it", () => {
  c.zoom(3);
  c.setContent({ w: 1920, h: 1080 });
  assert.equal(c.view.zoom, 3);
  c.setContent({ w: 2560, h: 1440 });
  assert.equal(c.view.zoom, 1);
});
