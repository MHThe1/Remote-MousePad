import { test } from "node:test";
import assert from "node:assert/strict";
import { pointerGain } from "./pointer.ts";

const off = { pointerSpeed: 1.8, acceleration: false };
const on = { pointerSpeed: 1.8, acceleration: true };

test("without acceleration the gain is the pointer speed at any finger speed", () => {
  for (const v of [0, 0.1, 1, 5, 50]) assert.equal(pointerGain(v, off), 1.8);
});

test("with acceleration a normal-speed move keeps the pointer speed", () => {
  assert.equal(pointerGain(1, on), 1.8);
});

test("with acceleration slow moves are more precise", () => {
  assert.ok(pointerGain(0.25, on) < 1.8);
  assert.ok(pointerGain(0, on) > 0, "slow moves still move");
});

test("with acceleration fast flicks travel further but are capped", () => {
  assert.ok(pointerGain(3, on) > 1.8);
  assert.equal(pointerGain(50, on), 1.8 * 2.5);
  assert.equal(pointerGain(Infinity, on), 1.8 * 2.5);
});

test("a bad speed measurement does not produce a bad gain", () => {
  assert.equal(pointerGain(NaN, on), pointerGain(0, on));
  assert.equal(pointerGain(-3, on), pointerGain(0, on));
});
