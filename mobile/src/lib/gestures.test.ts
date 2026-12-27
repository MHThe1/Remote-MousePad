import { afterEach, beforeEach, mock, test } from "node:test";
import assert from "node:assert/strict";
import { DOUBLE_TAP_MS, GestureRecognizer, HOLD_MS, type Gesture } from "./gestures.ts";

let seen: Gesture[];
let tapDrag: boolean;
let g: GestureRecognizer;

beforeEach(() => {
  mock.timers.enable({ apis: ["setTimeout"] });
  seen = [];
  tapDrag = false;
  g = new GestureRecognizer((e) => seen.push(e), () => ({ slop: 10, tapDrag }));
});
afterEach(() => mock.timers.reset());

const types = () => seen.map((e) => e.type).filter((t) => t !== "down");
const last = () => seen[seen.length - 1];

function tap(x: number, y: number, t: number) {
  g.down(1, x, y, t);
  g.up(1, t + 50);
}

test("a quick touch is a tap", () => {
  tap(50, 60, 0);
  assert.deepEqual(last(), { type: "tap", x: 50, y: 60, fingers: 1, repeat: false });
});

test("a finger that trembles a little is still a tap, where it first touched", () => {
  g.down(1, 50, 60, 0);
  g.move(1, 55, 63, 20);
  g.up(1, 60);
  assert.deepEqual(last(), { type: "tap", x: 50, y: 60, fingers: 1, repeat: false });
});

test("a second tap nearby repeats at exactly the first position", () => {
  tap(50, 60, 0);
  tap(58, 71, 200);
  assert.deepEqual(last(), { type: "tap", x: 50, y: 60, fingers: 1, repeat: true });
});

test("a later or distant tap is a new one", () => {
  tap(50, 60, 0);
  tap(50, 60, 60 + DOUBLE_TAP_MS);
  assert.equal((last() as { repeat: boolean }).repeat, false);
  tap(150, 60, 600);
  assert.equal((last() as { repeat: boolean }).repeat, false);
});

test("holding, then lifting", () => {
  g.down(1, 50, 60, 0);
  mock.timers.tick(HOLD_MS);
  g.up(1, HOLD_MS + 20);
  assert.deepEqual(types(), ["hold", "holdTap"]);
});

test("holding, then moving drags from where the finger rested", () => {
  g.down(1, 50, 60, 0);
  mock.timers.tick(HOLD_MS);
  g.move(1, 70, 60, 500);
  g.move(1, 90, 65, 516);
  g.up(1, 530);
  assert.deepEqual(types(), ["hold", "dragStart", "dragMove", "dragMove", "dragEnd"]);
  assert.deepEqual(seen[2], { type: "dragStart", x: 50, y: 60 });
  assert.deepEqual(seen[4], { type: "dragMove", x: 90, y: 65, dx: 20, dy: 5, dt: 16 });
});

test("moving first is a swipe and never turns into a hold", () => {
  g.down(1, 50, 60, 0);
  g.move(1, 50, 80, 20);
  g.move(1, 50, 95, 36);
  mock.timers.tick(HOLD_MS);
  g.up(1, 40);
  assert.deepEqual(types(), ["swipeStart", "swipe", "swipe", "swipeEnd"]);
  assert.deepEqual(seen[2], { type: "swipe", x: 50, y: 80, dx: 0, dy: 10, dt: 16 }, "past the 10 px of tolerance");
  assert.deepEqual(seen[3], { type: "swipe", x: 50, y: 95, dx: 0, dy: 15, dt: 16 });
  assert.ok((last() as { vy: number }).vy > 0, "still moving when lifted");
});

test("a swipe that stops before lifting has no velocity", () => {
  g.down(1, 50, 60, 0);
  g.move(1, 50, 80, 20);
  g.move(1, 50, 95, 36);
  g.up(1, 300);
  assert.deepEqual(last(), { type: "swipeEnd", vx: 0, vy: 0 });
});

test("tap then touch-and-move drags only when tapDrag is on", () => {
  const run = () => {
    tap(50, 60, 0);
    seen.length = 0;
    g.down(1, 52, 60, 150);
    g.move(1, 80, 60, 170);
    g.up(1, 200);
    return types();
  };
  assert.deepEqual(run(), ["swipeStart", "swipe", "swipeEnd"]);
  g.cancel();
  tapDrag = true;
  assert.deepEqual(run(), ["dragStart", "dragMove", "dragEnd"]);
});

test("two- and three-finger taps report the first finger's position once", () => {
  for (const count of [2, 3]) {
    seen.length = 0;
    for (let i = 1; i <= count; i++) g.down(i, 40 * i, 60, 1000 * count + i * 10);
    for (let i = 1; i <= count; i++) g.up(i, 1000 * count + 100 + i);
    assert.deepEqual(types(), ["tap"]);
    assert.deepEqual(last(), { type: "tap", x: 40, y: 60, fingers: count, repeat: false });
  }
});

test("two fingers resting too long are not a tap", () => {
  g.down(1, 40, 60, 0);
  g.down(2, 90, 60, 10);
  mock.timers.tick(HOLD_MS);
  g.up(1, 900);
  g.up(2, 910);
  assert.deepEqual(types(), []);
});

test("two fingers moving together scroll, even with big steps per event", () => {
  g.down(1, 100, 300, 0);
  g.down(2, 100, 200, 5); // one above the other: the worst case for telling it from a pinch
  g.move(1, 100, 270, 16);
  g.move(2, 100, 170, 16);
  g.move(1, 100, 250, 32);
  g.move(2, 100, 150, 32);
  g.up(1, 40);
  g.up(2, 45);
  assert.deepEqual(types(), ["scrollStart", "scroll", "scroll", "scrollEnd"]);
  const dy = seen.reduce((sum, e) => sum + (e.type === "scroll" ? e.dy : 0), 0);
  assert.equal(dy, -20);
});

test("two fingers moving apart pinch around their midpoint", () => {
  g.down(1, 100, 100, 0);
  g.down(2, 200, 100, 5);
  g.move(1, 90, 100, 16);
  g.move(2, 215, 100, 16);
  g.move(2, 340, 100, 32);
  assert.deepEqual(types(), ["pinch"]);
  const pinch = last() as Extract<Gesture, { type: "pinch" }>;
  assert.equal(pinch.ratio, 2);
  assert.equal(pinch.x, 215);
});

test("a pinch with one finger resting works", () => {
  g.down(1, 100, 100, 0);
  g.down(2, 200, 100, 5);
  g.move(2, 230, 100, 16);
  g.move(2, 260, 100, 32);
  g.move(2, 300, 100, 48);
  assert.deepEqual(types(), ["pinch"]);
});

test("after a two-finger gesture the finger left behind does nothing", () => {
  g.down(1, 100, 100, 0);
  g.down(2, 200, 100, 5);
  g.move(1, 100, 130, 16);
  g.move(2, 200, 130, 16);
  g.up(2, 30);
  g.move(1, 100, 200, 48);
  g.up(1, 60);
  assert.deepEqual(types(), ["scrollStart", "scrollEnd"]);
  tap(10, 10, 1000);
  assert.equal(last().type, "tap", "and the next touch works again");
});

test("a second finger doesn't interrupt a drag", () => {
  g.down(1, 50, 60, 0);
  mock.timers.tick(HOLD_MS);
  g.move(1, 70, 60, 500);
  g.down(2, 200, 200, 510);
  g.move(2, 220, 220, 520);
  g.up(2, 530);
  g.move(1, 90, 60, 540);
  g.up(1, 560);
  assert.deepEqual(types(), ["hold", "dragStart", "dragMove", "dragMove", "dragEnd"]);
});

test("a cancelled touch ends a drag and never clicks", () => {
  g.down(1, 50, 60, 0);
  g.cancel();
  mock.timers.tick(HOLD_MS);
  assert.deepEqual(types(), []);
  g.down(1, 50, 60, 1000);
  mock.timers.tick(HOLD_MS);
  g.move(1, 90, 60, 1500);
  g.cancel();
  assert.equal(last().type, "dragEnd");
});
