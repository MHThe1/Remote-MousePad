/** Turns raw finger movement on the Screen tab into gestures. Knows nothing about the PC. */

export type Gesture =
  /** The first finger touched. */
  | { type: "down" }
  /** `repeat`: straight after another tap in the same place (its position is reused exactly). */
  | { type: "tap"; x: number; y: number; fingers: number; repeat: boolean }
  /** One finger has rested long enough: moving now drags, lifting now is a `holdTap`. */
  | { type: "hold"; x: number; y: number }
  | { type: "holdTap"; x: number; y: number }
  | { type: "dragStart"; x: number; y: number }
  | { type: "dragMove"; x: number; y: number; dx: number; dy: number; dt: number }
  | { type: "dragEnd" }
  | { type: "swipeStart"; x: number; y: number }
  | { type: "swipe"; x: number; y: number; dx: number; dy: number; dt: number }
  /** Velocities are CSS pixels per millisecond; 0 if the finger had stopped before lifting. */
  | { type: "swipeEnd"; vx: number; vy: number }
  | { type: "scrollStart"; x: number; y: number }
  | { type: "scroll"; dx: number; dy: number }
  | { type: "scrollEnd"; vx: number; vy: number }
  /** Two fingers: `ratio` scales around (x, y), which itself moved by (dx, dy). */
  | { type: "pinch"; x: number; y: number; ratio: number; dx: number; dy: number };

export interface GestureConfig {
  /** Movement (px) that still counts as resting. */
  slop: number;
  /** Tap, then touch again and move: drag, like a laptop touchpad. */
  tapDrag: boolean;
}

export const HOLD_MS = 450;
export const DOUBLE_TAP_MS = 350;
const DOUBLE_TAP_PX = 32;
const MULTI_TAP_MS = 350;
const HOLD_DRAG_PX = 4;
/** Two-finger movement before deciding between scrolling and pinching. */
const MULTI_SLOP = 10;
/** One finger moving this far while the other reports nothing is a pinch around the other. */
const LONE_FINGER_PX = 40;
/** A finger that hasn't moved for this long before lifting isn't flinging. */
const FLING_REST_MS = 60;

interface Finger { x: number; y: number; startX: number; startY: number; moved: boolean }

type State =
  | "idle" | "pending" | "held" | "dragging" | "swiping"
  | "multi" | "scrolling" | "pinching"
  /** Gesture over, waiting for the remaining fingers to lift. */
  | "done";

class Velocity {
  private vx = 0;
  private vy = 0;
  private last = 0;

  reset(t: number) {
    this.vx = this.vy = 0;
    this.last = t;
  }
  /** Returns the milliseconds since the previous sample. */
  add(dx: number, dy: number, t: number): number {
    const dt = Math.max(1, t - this.last);
    this.last = t;
    const k = Math.min(1, dt / 40); // smooth over roughly the last 40 ms
    this.vx += (dx / dt - this.vx) * k;
    this.vy += (dy / dt - this.vy) * k;
    return dt;
  }
  at(t: number) {
    return t - this.last > FLING_REST_MS ? { vx: 0, vy: 0 } : { vx: this.vx, vy: this.vy };
  }
}

export class GestureRecognizer {
  private readonly fingers = new Map<number, Finger>();
  private state: State = "idle";
  private primary = -1;
  private fingerCount = 0;
  private startTime = 0;
  private holdTimer: ReturnType<typeof setTimeout> | null = null;
  private lastTap: { x: number; y: number; t: number } | null = null;
  private secondTouch = false;
  private centre = { x: 0, y: 0, dist: 0 };
  private readonly velocity = new Velocity();
  private readonly emit: (g: Gesture) => void;
  private readonly config: () => GestureConfig;

  constructor(emit: (g: Gesture) => void, config: () => GestureConfig) {
    this.emit = emit;
    this.config = config;
  }

  down(id: number, x: number, y: number, t: number) {
    this.fingers.set(id, { x, y, startX: x, startY: y, moved: false });
    if (this.fingers.size === 1) {
      this.primary = id;
      this.fingerCount = 1;
      this.startTime = t;
      this.state = "pending";
      this.secondTouch = this.followsTap(x, y, t);
      this.velocity.reset(t);
      this.emit({ type: "down" });
      this.holdTimer = setTimeout(() => this.hold(), HOLD_MS);
      return;
    }
    // Extra fingers don't disturb a drag in progress.
    if (this.state === "held" || this.state === "dragging" || this.state === "done") return;
    this.clearHold();
    if (this.state === "swiping") this.emit({ type: "swipeEnd", vx: 0, vy: 0 });
    if (this.state === "scrolling") this.emit({ type: "scrollEnd", vx: 0, vy: 0 });
    this.state = "multi";
    this.fingerCount = Math.max(this.fingerCount, this.fingers.size);
    for (const f of this.fingers.values()) {
      f.startX = f.x;
      f.startY = f.y;
      f.moved = false;
    }
    this.centre = this.measure();
    this.velocity.reset(t);
  }

  move(id: number, x: number, y: number, t: number) {
    const f = this.fingers.get(id);
    if (!f) return;
    const dx = x - f.x;
    const dy = y - f.y;
    f.x = x;
    f.y = y;
    f.moved = true;
    const travelled = Math.hypot(x - f.startX, y - f.startY);

    switch (this.state) {
      case "pending":
        if (travelled <= this.config().slop) return;
        this.clearHold();
        if (this.secondTouch && this.config().tapDrag) {
          this.startDrag(f, t);
        } else {
          this.state = "swiping";
          this.velocity.reset(t);
          this.emit({ type: "swipeStart", x: f.startX, y: f.startY });
          // Only the resting tolerance is lost, not the whole first step.
          const rest = 1 - this.config().slop / travelled;
          this.emit({ type: "swipe", x, y, dx: (x - f.startX) * rest, dy: (y - f.startY) * rest, dt: 16 });
        }
        return;
      case "held":
        if (travelled > HOLD_DRAG_PX) this.startDrag(f, t);
        return;
      case "dragging":
        if (id === this.primary) this.emit({ type: "dragMove", x, y, dx, dy, dt: this.velocity.add(dx, dy, t) });
        return;
      case "swiping":
        this.emit({ type: "swipe", x, y, dx, dy, dt: this.velocity.add(dx, dy, t) });
        return;
      case "multi":
        this.classify(t);
        return;
      case "scrolling":
      case "pinching":
        this.multiMove(t);
        return;
    }
  }

  up(id: number, t: number) {
    const f = this.fingers.get(id);
    if (!f) return;
    this.fingers.delete(id);
    this.clearHold();
    switch (this.state) {
      case "pending":
        this.tap(f.startX, f.startY, t);
        break;
      case "held":
        if (id !== this.primary) return;
        this.emit({ type: "holdTap", x: f.startX, y: f.startY });
        break;
      case "dragging":
        if (id !== this.primary) return;
        this.emit({ type: "dragEnd" });
        break;
      case "swiping":
        this.emit({ type: "swipeEnd", ...this.velocity.at(t) });
        break;
      case "scrolling":
        this.emit({ type: "scrollEnd", ...this.velocity.at(t) });
        break;
      case "multi":
        if (t - this.startTime <= MULTI_TAP_MS) {
          const first = id === this.primary ? f : this.fingers.get(this.primary) ?? f;
          this.emit({ type: "tap", x: first.startX, y: first.startY, fingers: this.fingerCount, repeat: false });
        }
        break;
    }
    this.state = this.fingers.size === 0 ? "idle" : "done";
  }

  /** The phone took the touch away (notification, system gesture): stop without clicking. */
  cancel() {
    this.clearHold();
    this.fingers.clear();
    if (this.state === "dragging") this.emit({ type: "dragEnd" });
    if (this.state === "swiping") this.emit({ type: "swipeEnd", vx: 0, vy: 0 });
    if (this.state === "scrolling") this.emit({ type: "scrollEnd", vx: 0, vy: 0 });
    this.state = "idle";
    this.lastTap = null;
  }

  private followsTap(x: number, y: number, t: number): boolean {
    const last = this.lastTap;
    return !!last && t - last.t <= DOUBLE_TAP_MS && Math.hypot(x - last.x, y - last.y) <= DOUBLE_TAP_PX;
  }

  private tap(x: number, y: number, t: number) {
    // Reuse the first tap's position: Windows only sees a double click if both hit one spot.
    const at = this.secondTouch && this.lastTap ? this.lastTap : { x, y };
    this.emit({ type: "tap", x: at.x, y: at.y, fingers: 1, repeat: this.secondTouch });
    this.lastTap = { x: at.x, y: at.y, t };
  }

  private hold() {
    this.holdTimer = null;
    const f = this.fingers.get(this.primary);
    if (!f || this.state !== "pending") return;
    this.state = "held";
    this.emit({ type: "hold", x: f.startX, y: f.startY });
  }

  private startDrag(f: Finger, t: number) {
    this.state = "dragging";
    this.velocity.reset(t);
    this.emit({ type: "dragStart", x: f.startX, y: f.startY });
    this.emit({ type: "dragMove", x: f.x, y: f.y, dx: f.x - f.startX, dy: f.y - f.startY, dt: 16 });
  }

  /** Both fingers going the same way scroll; anything else is a pinch. */
  private classify(t: number) {
    const [a, b] = [...this.fingers.values()];
    const [ax, ay, bx, by] = [a.x - a.startX, a.y - a.startY, b.x - b.startX, b.y - b.startY];
    const lengths = [Math.hypot(ax, ay), Math.hypot(bx, by)];
    const longest = Math.max(...lengths);
    if (longest <= MULTI_SLOP) return;
    // Fingers report one at a time, so wait for both before comparing them.
    if (!(a.moved && b.moved) && longest < LONE_FINGER_PX) return;
    const together = ax * bx + ay * by > 0 && Math.min(...lengths) > longest * 0.4;
    this.centre = this.measure();
    this.velocity.reset(t);
    if (together) {
      this.state = "scrolling";
      this.emit({ type: "scrollStart", x: this.centre.x, y: this.centre.y });
    } else {
      this.state = "pinching";
    }
  }

  private multiMove(t: number) {
    const next = this.measure();
    const dx = next.x - this.centre.x;
    const dy = next.y - this.centre.y;
    if (this.state === "scrolling") {
      this.velocity.add(dx, dy, t);
      this.emit({ type: "scroll", dx, dy });
    } else {
      const ratio = this.centre.dist > 0 ? next.dist / this.centre.dist : 1;
      this.emit({ type: "pinch", x: next.x, y: next.y, ratio, dx, dy });
    }
    this.centre = next;
  }

  /** Midpoint and distance of the first two fingers. */
  private measure() {
    const [a, b] = [...this.fingers.values()];
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, dist: Math.hypot(a.x - b.x, a.y - b.y) };
  }

  private clearHold() {
    if (this.holdTimer) clearTimeout(this.holdTimer);
    this.holdTimer = null;
  }
}
