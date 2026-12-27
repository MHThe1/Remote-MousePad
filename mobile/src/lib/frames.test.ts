import { test } from "node:test";
import assert from "node:assert/strict";
import { FRAME_KIND_CURSOR, FRAME_KIND_JPEG, parseCursorShape, parseFrame } from "./frames.ts";

const message = (bytes: number[]) => new Uint8Array(bytes).buffer;

test("parseFrame reads the stream id and the JPEG payload", () => {
  const frame = parseFrame(message([FRAME_KIND_JPEG, 0, 0, 1, 2, 0xff, 0xd8, 0xaa]));
  assert.ok(frame);
  assert.equal(frame.streamId, 258);
  assert.deepEqual([...frame.jpeg], [0xff, 0xd8, 0xaa]);
});

test("parseFrame reads stream ids as unsigned 32-bit", () => {
  const frame = parseFrame(message([FRAME_KIND_JPEG, 0xff, 0xff, 0xff, 0xff, 0xff, 0xd8]));
  assert.equal(frame?.streamId, 4294967295);
});

test("parseFrame ignores unknown kinds and truncated messages", () => {
  assert.equal(parseFrame(message([9, 0, 0, 0, 1, 0xff, 0xd8])), null);
  assert.equal(parseFrame(message([FRAME_KIND_JPEG, 0, 0])), null);
  assert.equal(parseFrame(message([FRAME_KIND_JPEG, 0, 0, 0, 1])), null, "no image data");
});

const pointer = [FRAME_KIND_CURSOR, 0, 0, 1, 2, 0, 1, 0, 2, 0, 3, 0, 4, 9, 8, 7, 6, 5, 4, 3, 2];

test("parseCursorShape reads the size, hotspot and pixels", () => {
  const shape = parseCursorShape(message(pointer));
  assert.ok(shape);
  assert.deepEqual([shape.id, shape.width, shape.height, shape.hotX, shape.hotY], [258, 1, 2, 3, 4]);
  assert.deepEqual([...shape.rgba], [9, 8, 7, 6, 5, 4, 3, 2]);
});

test("parseCursorShape ignores other kinds and incomplete pixels", () => {
  assert.equal(parseCursorShape(message([FRAME_KIND_JPEG, ...pointer.slice(1)])), null);
  assert.equal(parseCursorShape(message(pointer.slice(0, -1))), null);
});
