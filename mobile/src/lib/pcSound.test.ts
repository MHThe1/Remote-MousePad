import { test } from "node:test";
import assert from "node:assert/strict";
import { FRAME_KIND_SOUND, parseSound, SoundSchedule } from "./pcSound.ts";

const PIECE = 0.01;
const near = (a: number | null, b: number) => assert.ok(a !== null && Math.abs(a - b) < 1e-6, `${a} is not ${b}`);

test("pieces follow each other exactly, however unevenly they arrive", () => {
  const s = new SoundSchedule();
  const first = s.place(1, PIECE)!;
  near(first, 1.06);
  near(s.place(1.03, PIECE), first + PIECE);
  near(s.place(1.03, PIECE), first + 2 * PIECE);
  near(s.place(1.04, PIECE), first + 3 * PIECE);
});

test("a network gap makes the delay longer, up to a limit", () => {
  const s = new SoundSchedule();
  s.place(1, PIECE); // plays until 1.07
  near(s.place(1.1, PIECE), 1.2);
  let now = 1.1;
  for (let i = 0; i < 10; i++) {
    now += 0.35;
    s.place(now, PIECE);
  }
  near(s.place(now + 0.35, PIECE), now + 0.35 + 0.24);
});

test("silence on the PC doesn't", () => {
  const s = new SoundSchedule();
  s.place(1, PIECE);
  near(s.place(20, PIECE), 20.06);
});

test("a long calm period shortens the delay again", () => {
  const s = new SoundSchedule();
  s.place(1, PIECE);
  near(s.place(1.1, PIECE), 1.2);
  near(s.place(40, PIECE), 40.06);
});

test("a pile-up after a stall is skipped instead of staying behind", () => {
  const s = new SoundSchedule();
  const played = Array.from({ length: 100 }, () => s.place(1, PIECE)).filter((at) => at !== null);
  assert.ok(played.length < 20, `${played.length} pieces queued`);
  assert.ok(s.place(1.1, PIECE) !== null, "carries on once caught up");
});

test("messages split into left and right", () => {
  const data = new Uint8Array([FRAME_KIND_SOUND, 0x00, 0x40, 0x00, 0xc0, 0xff, 0x7f, 0x00, 0x80]).buffer;
  const [left, right] = parseSound(data)!;
  assert.deepEqual([...left].map((v) => Math.round(v * 100) / 100), [0.5, 1]);
  assert.deepEqual([...right], [-0.5, -1]);
  assert.equal(parseSound(new Uint8Array([1, 0, 0, 0, 0, 0]).buffer), null, "a screen frame");
});
