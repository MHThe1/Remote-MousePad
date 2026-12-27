/**
 * Controls the PC from the Screen tab: gestures in, commands and view changes out.
 *
 * - "touch": things happen where the finger is. Swiping moves what you see: the zoomed view, or
 *   the page under the finger when the whole screen is visible.
 * - "trackpad": the finger moves the PC's pointer from anywhere, for precise work.
 *
 * In both, holding then moving drags, and two fingers scroll or zoom.
 */

import type { Gesture } from "./gestures.ts";
import type { Mod } from "./modifiers.ts";
import { pointerGain } from "./pointer.ts";
import { Accumulator, SCROLL_UNITS_PER_PX } from "./scroll.ts";
import { DEFAULT_SETTINGS, type Settings } from "./settings.ts";
import {
  boxToContent, contentToBox, fitView, followPoint, panBy, resizeView, viewScale, zoomTo,
  type Point, type Size, type View,
} from "./viewport.ts";

export type Button = "left" | "right" | "middle";
export type Feedback = "tap" | "double" | "right" | "hold";

export interface ControlDeps {
  send(msg: object): void;
  settings(): Pick<Settings, "screenPointer" | "pointerSpeed" | "acceleration" | "scrollSpeed" | "naturalScroll">;
  /** Modifiers to apply to the next click only (the key bar's one-shot Ctrl, Shift...). */
  takeModifiers(): Mod[];
  feedback(kind: Feedback): void;
  /** The view or the pointer changed: redraw. */
  changed(): void;
  now(): number;
}

/** Wheel units per PC pixel, so a page moves with the finger (a notch scrolls about 100 px). */
const SCROLL_UNITS_PER_PC_PX = 1.2;
/** Keep the pointer out of the outer fifth of the view while moving it. */
const FOLLOW_MARGIN = 0.2;
/** Dragging this close to the edge of a zoomed view scrolls the view. */
const EDGE_PX = 36;
const EDGE_SPEED = 0.6; // px per ms at the very edge
/** Fling slow-down: speed left after 1 ms, and the speed (px/ms) at which it stops. */
const FLING_DECAY = 0.996;
const FLING_MIN = 0.05;
const FLING_MAX = 4;
/** After moving the pointer ourselves, ignore the PC's reports of where it was before. */
export const LOCAL_POINTER_MS = 200;

export class ScreenController {
  box: Size = { w: 0, h: 0 };
  content: Size = { w: 1920, h: 1080 };
  view: View = { zoom: 1, x: 0, y: 0 };
  /** The PC's pointer in monitor pixels, or null while it's hidden or on another monitor. */
  pointer: Point | null = null;

  private readonly deps: ControlDeps;
  private readonly held = new Set<Button>();
  private dragging = false;
  /** This swipe has been dragging with an on-screen button; it stays a drag until it ends. */
  private buttonSwipe = false;
  /** Where the finger is during a touch-mode drag (for scrolling the view at its edges). */
  private dragPoint: Point | null = null;
  private fling: { kind: "pan" | "scroll"; vx: number; vy: number } | null = null;
  private lastSent: Point | null = null;
  private lastMoveAt = -Infinity;
  private readonly wheelX = new Accumulator();
  private readonly wheelY = new Accumulator();

  constructor(deps: ControlDeps) {
    this.deps = deps;
  }

  /* ── View ──────────────────────────────────────────────── */

  resize(box: Size) {
    if (box.w === this.box.w && box.h === this.box.h) return;
    const from = this.box;
    this.box = box;
    this.setView(resizeView(this.view, from, box, this.content));
  }

  setContent(content: Size) {
    if (content.w === this.content.w && content.h === this.content.h) return;
    this.content = content;
    this.resetView();
  }

  resetView() {
    this.fling = null;
    this.setView(fitView(this.box, this.content));
  }

  /** Zoom around a point in the box (its centre by default). */
  zoom(zoom: number, focus: Point = { x: this.box.w / 2, y: this.box.h / 2 }) {
    this.setView(zoomTo(this.view, zoom, focus, this.box, this.content));
  }

  get zoomed(): boolean {
    return this.view.zoom > 1.02;
  }

  pointerInBox(): Point | null {
    return this.pointer && contentToBox(this.pointer, this.view, this.box, this.content);
  }

  /* ── Pointer ───────────────────────────────────────────── */

  /**
   * The PC reports where its pointer is. Returns false if that was ignored because we just moved
   * it ourselves; ask again after `LOCAL_POINTER_MS`, as the PC reports each position only once.
   */
  serverPointer(x: number, y: number, visible: boolean): boolean {
    if (this.deps.now() - this.lastMoveAt < LOCAL_POINTER_MS) return false;
    this.pointer = visible ? { x, y } : null;
    this.lastSent = null;
    this.deps.changed();
    return true;
  }

  /** A mouse (when the remote is open on a computer) moves the pointer directly. */
  moveToBoxPoint(p: Point) {
    this.movePointer(boxToContent(p, this.view, this.box, this.content));
  }

  scrollWheel(dx: number, dy: number) {
    this.wheel(dx, dy);
  }

  /** Press or release a mouse button, from the on-screen buttons or a real mouse. */
  button(button: Button, pressed: boolean) {
    if (pressed === this.held.has(button)) return;
    if (pressed) this.held.add(button);
    else this.held.delete(button);
    this.deps.send({ type: pressed ? "mouse_down" : "mouse_up", button });
  }

  /** Let go of everything (leaving the tab, losing the connection). */
  releaseAll() {
    this.fling = null;
    this.endDrag();
    for (const button of [...this.held]) this.button(button, false);
  }

  /* ── Gestures ──────────────────────────────────────────── */

  gesture(g: Gesture) {
    const trackpad = this.deps.settings().screenPointer === "trackpad";
    switch (g.type) {
      case "down":
        this.fling = null;
        break;
      case "tap":
        // With an on-screen button held, a tap only places the pointer.
        if (!trackpad) this.moveToBoxPoint(g);
        if (this.held.size > 0) break;
        this.click(g.fingers === 1 ? "left" : g.fingers === 2 ? "right" : "middle", g.repeat);
        break;
      case "hold":
        this.deps.feedback("hold");
        break;
      case "holdTap":
        if (!trackpad) this.moveToBoxPoint(g);
        if (this.held.size === 0) this.click("right", false);
        break;
      case "dragStart":
        if (!trackpad) this.moveToBoxPoint(g);
        if (!this.held.has("left")) {
          this.dragging = true;
          this.button("left", true);
        }
        break;
      case "dragMove":
        if (trackpad) {
          this.nudgePointer(g.dx, g.dy, g.dt);
        } else {
          this.dragPoint = { x: g.x, y: g.y };
          this.moveToBoxPoint(g);
        }
        break;
      case "dragEnd":
        this.endDrag();
        break;
      case "swipeStart":
        this.wheelX.reset();
        this.wheelY.reset();
        this.buttonSwipe = false;
        // The wheel acts on whatever is under the pointer.
        if (!trackpad && (this.held.size > 0 || !this.zoomed)) this.moveToBoxPoint(g);
        break;
      case "swipe":
        if (trackpad) {
          this.nudgePointer(g.dx, g.dy, g.dt);
        } else if (this.held.size > 0 || this.buttonSwipe) {
          this.buttonSwipe = true;
          this.dragPoint = { x: g.x, y: g.y };
          this.moveToBoxPoint(g);
        } else if (this.zoomed) {
          this.pan(g.dx, g.dy);
        } else {
          this.scrollByFinger(g.dx, g.dy);
        }
        break;
      case "swipeEnd":
        this.dragPoint = null;
        if (!trackpad && !this.buttonSwipe) this.startFling(this.zoomed ? "pan" : "scroll", g.vx, g.vy);
        break;
      case "scrollStart":
        this.wheelX.reset();
        this.wheelY.reset();
        if (!trackpad) this.moveToBoxPoint(g);
        break;
      case "scroll":
        this.scrollByFinger(g.dx, g.dy);
        break;
      case "scrollEnd":
        this.startFling("scroll", g.vx, g.vy);
        break;
      case "pinch": {
        const zoom = this.view.zoom * g.ratio;
        const moved = panBy(this.view, g.dx, g.dy, this.box, this.content);
        this.setView(zoomTo(moved, zoom, g, this.box, this.content));
        break;
      }
    }
  }

  /* ── Animation: flings and edge scrolling ──────────────── */

  get animating(): boolean {
    return this.fling !== null || this.edgePush() !== null;
  }

  /** Advance by `dt` ms; call once per frame while `animating`. */
  tick(dt: number) {
    const f = this.fling;
    if (f) {
      if (f.kind === "pan") this.pan(f.vx * dt, f.vy * dt);
      else this.scrollByFinger(f.vx * dt, f.vy * dt);
      const decay = FLING_DECAY ** dt;
      f.vx *= decay;
      f.vy *= decay;
      if (Math.hypot(f.vx, f.vy) < FLING_MIN) this.fling = null;
    }
    const push = this.edgePush();
    if (push && this.dragPoint) {
      this.pan(push.x * dt, push.y * dt);
      this.moveToBoxPoint(this.dragPoint);
    }
  }

  private edgePush(): Point | null {
    const p = this.dragPoint;
    if (!p || !this.zoomed) return null;
    const push = (pos: number, length: number) => {
      const depth = Math.max(0, EDGE_PX - pos) - Math.max(0, pos - (length - EDGE_PX));
      return (Math.min(EDGE_PX, Math.max(-EDGE_PX, depth)) / EDGE_PX) * EDGE_SPEED;
    };
    const v = { x: push(p.x, this.box.w), y: push(p.y, this.box.h) };
    const next = panBy(this.view, v.x, v.y, this.box, this.content);
    return next.x === this.view.x && next.y === this.view.y ? null : v;
  }

  private startFling(kind: "pan" | "scroll", vx: number, vy: number) {
    const speed = Math.hypot(vx, vy);
    if (speed < FLING_MIN * 4) return;
    const k = Math.min(1, FLING_MAX / speed);
    this.fling = { kind, vx: vx * k, vy: vy * k };
    this.deps.changed();
  }

  /* ── Helpers ───────────────────────────────────────────── */

  private setView(view: View) {
    this.view = view;
    this.deps.changed();
  }

  private pan(dx: number, dy: number) {
    this.setView(panBy(this.view, dx, dy, this.box, this.content));
  }

  private endDrag() {
    this.dragPoint = null;
    if (!this.dragging) return;
    this.dragging = false;
    this.button("left", false);
  }

  private click(button: Button, repeat: boolean) {
    const mods = this.deps.takeModifiers();
    for (const key of mods) this.deps.send({ type: "key_down", key });
    this.deps.send({ type: "mouse_click", button });
    for (const key of [...mods].reverse()) this.deps.send({ type: "key_up", key });
    this.deps.feedback(button !== "left" ? "right" : repeat ? "double" : "tap");
  }

  /**
   * Move the pointer by a finger movement. At the default pointer speed it covers the same
   * distance on the phone's screen as the finger, so zooming in makes it more precise.
   */
  private nudgePointer(dx: number, dy: number, dt: number) {
    const gain = pointerGain(Math.hypot(dx, dy) / Math.max(1, dt), this.deps.settings())
      / DEFAULT_SETTINGS.pointerSpeed;
    const scale = viewScale(this.view, this.box, this.content) || 1;
    const from = this.pointer
      ?? boxToContent({ x: this.box.w / 2, y: this.box.h / 2 }, this.view, this.box, this.content);
    this.movePointer({
      x: Math.min(this.content.w - 1, Math.max(0, from.x + (dx * gain) / scale)),
      y: Math.min(this.content.h - 1, Math.max(0, from.y + (dy * gain) / scale)),
    });
    this.setView(followPoint(this.view, this.pointer!, FOLLOW_MARGIN, this.box, this.content));
  }

  private movePointer(to: Point) {
    this.pointer = to;
    this.lastMoveAt = this.deps.now();
    const pixel = { x: Math.round(to.x), y: Math.round(to.y) };
    if (pixel.x !== this.lastSent?.x || pixel.y !== this.lastSent?.y) {
      this.lastSent = pixel;
      this.deps.send({ type: "mouse_move_abs", ...pixel });
    }
    this.deps.changed();
  }

  /** Scroll by a finger movement in CSS pixels. */
  private scrollByFinger(dx: number, dy: number) {
    // Fingers never move perfectly straight; don't let a page drift sideways while scrolling.
    if (Math.abs(dx) < Math.abs(dy) / 2) dx = 0;
    else if (Math.abs(dy) < Math.abs(dx) / 2) dy = 0;
    const { screenPointer, scrollSpeed, naturalScroll } = this.deps.settings();
    // In touch mode the page sticks to the finger; a trackpad scrolls like the Mouse tab.
    const perPx = screenPointer === "trackpad"
      ? SCROLL_UNITS_PER_PX
      : SCROLL_UNITS_PER_PC_PX / (viewScale(this.view, this.box, this.content) || 1);
    const k = perPx * scrollSpeed * (naturalScroll ? -1 : 1);
    this.wheel(dx * k, dy * k);
  }

  private wheel(dx: number, dy: number) {
    const x = this.wheelX.take(dx);
    const y = this.wheelY.take(dy);
    if (x !== 0 || y !== 0) this.deps.send({ type: "scroll", dx: x, dy: y });
  }
}
