import { test } from "node:test";
import assert from "node:assert/strict";
import {
  Accumulator,
  SCROLL_UNITS_PER_PX,
  scrollButtonDelta,
  twoFingerScrollUnits,
} from "./scroll.ts";

test("Accumulator emits whole units and carries the fraction", () => {
  const acc = new Accumulator();
  assert.equal(acc.take(0.4), 0);
  assert.equal(acc.take(0.4), 0);
  assert.equal(acc.take(0.4), 1); // 1.2 → 1, 0.2 carried
  assert.equal(acc.take(0.9), 1); // 1.1 → 1
});

test("Accumulator handles negative movement symmetrically", () => {
  const acc = new Accumulator();
  assert.equal(acc.take(-0.6), 0);
  assert.equal(acc.take(-0.6), -1);
});

test("Accumulator reset drops the carried fraction", () => {
  const acc = new Accumulator();
  acc.take(0.9);
  acc.reset();
  assert.equal(acc.take(0.2), 0);
});

test("slow movement is not lost", () => {
  // 30 events of 0.5px each used to round to 0 every time.
  const acc = new Accumulator();
  let total = 0;
  for (let i = 0; i < 30; i++) total += acc.take(0.5 * 1.8);
  assert.equal(total, 27);
});

test("scroll buttons follow the protocol: positive dy scrolls down", () => {
  assert.ok(scrollButtonDelta("up") < 0);
  assert.ok(scrollButtonDelta("down") > 0);
  assert.equal(scrollButtonDelta("down"), 360); // 3 notches
});

test("two-finger scroll is natural: fingers moving up scroll the page down", () => {
  assert.equal(twoFingerScrollUnits(100, 90), 10 * SCROLL_UNITS_PER_PX);
  assert.equal(twoFingerScrollUnits(90, 100), -10 * SCROLL_UNITS_PER_PX);
});

test("scroll speed multiplies the two-finger scroll", () => {
  assert.equal(twoFingerScrollUnits(100, 90, { speed: 2 }), 20 * SCROLL_UNITS_PER_PX);
  assert.equal(twoFingerScrollUnits(100, 90, { speed: 0.5 }), 5 * SCROLL_UNITS_PER_PX);
});

test("turning natural scrolling off reverses the direction", () => {
  assert.equal(twoFingerScrollUnits(100, 90, { natural: false }), -10 * SCROLL_UNITS_PER_PX);
});

test("no options keeps the original behaviour", () => {
  assert.equal(twoFingerScrollUnits(100, 90, {}), twoFingerScrollUnits(100, 90));
});
