import { test } from "node:test";
import assert from "node:assert/strict";
import {
  boxToContent, clampView, contentToBox, fitView, followPoint, maxZoom, panBy, resizeView, zoomTo,
} from "./viewport.ts";

const box = { w: 400, h: 600 };
const pc = { w: 1920, h: 1080 };
const near = (a: number, b: number, message?: string) =>
  assert.ok(Math.abs(a - b) < 1e-6, message ?? `${a} ≈ ${b}`);

test("the whole screen fits and is centred at zoom 1", () => {
  const v = fitView(box, pc);
  assert.equal(v.zoom, 1);
  near(v.x, 0);
  near(v.y, (600 - 225) / 2);
});

test("box and PC positions convert back and forth", () => {
  const v = zoomTo(fitView(box, pc), 3, { x: 100, y: 300 }, box, pc);
  const p = boxToContent({ x: 210, y: 280 }, v, box, pc);
  const back = contentToBox(p, v, box, pc);
  near(back.x, 210);
  near(back.y, 280);
});

test("positions outside the picture are clamped to the last PC pixel", () => {
  const v = fitView(box, pc);
  assert.deepEqual(boxToContent({ x: 9999, y: 0 }, v, box, pc), { x: 1919, y: 0 });
});

test("zooming keeps the point under the fingers in place", () => {
  const v = zoomTo(fitView(box, pc), 4, { x: 200, y: 300 }, box, pc); // tall enough to fill the box
  const focus = { x: 150, y: 320 };
  const before = boxToContent(focus, v, box, pc);
  const after = boxToContent(focus, zoomTo(v, 5, focus, box, pc), box, pc);
  near(after.x, before.x);
  near(after.y, before.y);
});

test("zoom stays between fit and the maximum", () => {
  const v = fitView(box, pc);
  assert.equal(zoomTo(v, 0.2, { x: 0, y: 0 }, box, pc).zoom, 1);
  assert.equal(zoomTo(v, 99, { x: 0, y: 0 }, box, pc).zoom, maxZoom(box, pc));
});

test("4K screens can be zoomed in further than 8x", () => {
  assert.equal(maxZoom({ w: 1920, h: 1080 }, pc), 8);
  assert.ok(maxZoom(box, { w: 3840, h: 2160 }) > 15);
});

test("panning can't pull the picture off the box", () => {
  const v = zoomTo(fitView(box, pc), 4, { x: 200, y: 300 }, box, pc);
  assert.equal(panBy(v, 1e6, 1e6, box, pc).x, 0);
  near(panBy(v, -1e6, 0, box, pc).x, 400 - 1600);
});

test("a resize keeps the zoom and the centre of attention", () => {
  const v = panBy(zoomTo(fitView(box, pc), 5, { x: 200, y: 300 }, box, pc), 90, -40, box, pc);
  const small = { w: 400, h: 350 };
  const before = boxToContent({ x: 200, y: 300 }, v, box, pc);
  const resized = resizeView(v, box, small, pc);
  const after = boxToContent({ x: 200, y: 175 }, resized, small, pc);
  assert.equal(resized.zoom, 5);
  near(after.x, before.x);
  near(after.y, before.y);
});

test("a first resize from nothing just fits", () => {
  assert.deepEqual(resizeView({ zoom: 3, x: 5, y: 5 }, { w: 0, h: 0 }, box, pc), fitView(box, pc));
});

test("following moves the view only when the point nears an edge", () => {
  const v = zoomTo(fitView(box, pc), 4, { x: 200, y: 300 }, box, pc);
  const middle = boxToContent({ x: 200, y: 300 }, v, box, pc);
  assert.deepEqual(followPoint(v, middle, 0.2, box, pc), clampView(v, box, pc));
  const edge = boxToContent({ x: 390, y: 300 }, v, box, pc);
  near(contentToBox(edge, followPoint(v, edge, 0.2, box, pc), box, pc).x, 320);
});
