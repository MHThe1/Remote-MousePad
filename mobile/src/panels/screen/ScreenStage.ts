/**
 * The live picture of the PC: plays its video (or JPEG frames until that runs, or where it can't),
 * draws the PC's pointer and feeds touches to the controller. Everything here changes many times
 * per second, so it works on the DOM directly and tells React only about the few things its
 * buttons show.
 */

import { ws, type MonitorInfo, type ServerMessage } from "../../ws";
import { hapticDouble, hapticMedium, hapticRightClick, hapticTap } from "../../haptics";
import { parseCursorShape, parseFrame, type CursorShape } from "../../lib/frames";
import { GestureRecognizer } from "../../lib/gestures";
import { LiveVideo, videoSupported } from "../../lib/liveVideo";
import type { Mod } from "../../lib/modifiers";
import { LOCAL_POINTER_MS, ScreenController, type Button, type Feedback } from "../../lib/screenControl";
import { PcSound } from "../../lib/pcSound";
import { settingsStore } from "../../lib/settings";
import { maxZoom, viewScale } from "../../lib/viewport";

export interface StageState {
  /** Nothing to show yet, live, hidden by Windows (lock screen, admin prompt), or offline. */
  status: "loading" | "live" | "blocked" | "offline";
  monitors: MonitorInfo[];
  monitor: number;
  /** Rounded to 0.1. */
  zoom: number;
  maxZoom: number;
  /** Showing live video rather than separate images. */
  video: boolean;
}

export interface StageElements {
  surface: HTMLElement;
  screen: HTMLCanvasElement;
  video: HTMLVideoElement;
  pointer: HTMLCanvasElement;
  /** Ring shown under a finger that is ready to drag. */
  ring: HTMLElement;
}

type DecodedFrame = ImageBitmap | HTMLImageElement;

/** Decode off the main thread where supported (iOS 15+); fall back to an <img> elsewhere. */
async function decodeFrame(jpeg: Uint8Array<ArrayBuffer>): Promise<DecodedFrame> {
  const blob = new Blob([jpeg], { type: "image/jpeg" });
  if (typeof createImageBitmap === "function") return createImageBitmap(blob);
  const url = URL.createObjectURL(blob);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    return img;
  } finally {
    URL.revokeObjectURL(url);
  }
}

function releaseFrame(frame: DecodedFrame) {
  if (!(frame instanceof HTMLImageElement)) frame.close();
}

/** After video that was working breaks off, wait this long before trying it again. */
const VIDEO_RETRY_MS = 5000;
/**
 * Video that never got going is tried again after this long, then twice that, and so on: Windows
 * may still be asking whether to let MouseRemote through its firewall.
 */
const FIRST_VIDEO_RETRY_MS = 10_000;
const MAX_VIDEO_RETRIES = 5;

/** The PC's pointer is drawn at least this tall (CSS px), or it would vanish on a phone. */
const MIN_POINTER_PX = 22;
const MOUSE_BUTTONS: Button[] = ["left", "middle", "right"];
/** Browsers report wheel movement in pixels; about 100 of them make one notch (120). */
const WHEEL_UNITS_PER_PX = 1.2;

const FEEDBACK: Record<Feedback, () => void> = {
  tap: hapticTap,
  double: hapticDouble,
  right: hapticRightClick,
  hold: hapticMedium,
};

/** Shown until the PC sends its real pointer image. */
function defaultPointer(): CursorShape & { image: HTMLCanvasElement } {
  const image = document.createElement("canvas");
  image.width = image.height = 32;
  const g = image.getContext("2d");
  if (g) {
    g.beginPath();
    [[1, 1], [1, 22], [6, 17], [10, 26], [14, 24], [10, 16], [17, 16]].forEach(([x, y]) => g.lineTo(x, y));
    g.closePath();
    g.fillStyle = "#fff";
    g.strokeStyle = "#000";
    g.lineWidth = 1.5;
    g.fill();
    g.stroke();
  }
  return { id: -1, width: 32, height: 32, hotX: 1, hotY: 1, rgba: new Uint8ClampedArray(0), image };
}

export class ScreenStage {
  readonly control: ScreenController;
  private state: StageState = { status: "loading", monitors: [], monitor: 0, zoom: 1, maxZoom: 8, video: false };
  private readonly listeners = new Set<() => void>();
  private readonly gestures: GestureRecognizer;
  private takeModifiers: () => Mod[] = () => [];

  private el: StageElements | null = null;
  private raf = 0;
  private lastTick = 0;
  private rect = { left: 0, top: 0 };
  private streamId: number | null = null;
  private received = 0;
  private drawn = 0;
  private readonly sound = new PcSound();
  private live: LiveVideo | null = null;
  /** Whether the current stream should be upgraded to video. */
  private wantVideo = false;
  private videoRetry: ReturnType<typeof setTimeout> | undefined;
  private videoRetries = 0;
  private pointerTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly shapes = new Map<number, CursorShape>();
  private shapeId = -1;
  private drawnShape: CursorShape | null = null;

  constructor() {
    this.control = new ScreenController({
      send: (msg) => ws.send(msg),
      settings: settingsStore.get,
      takeModifiers: () => this.takeModifiers(),
      feedback: (kind) => {
        FEEDBACK[kind]();
        if (kind === "hold") this.el?.ring.classList.add("visible");
      },
      changed: () => this.redraw(),
      now: () => performance.now(),
    });
    this.gestures = new GestureRecognizer((g) => this.control.gesture(g), () => {
      const trackpad = settingsStore.get().screenPointer === "trackpad";
      return { slop: trackpad ? 5 : 10, tapDrag: trackpad };
    });
  }

  /* ── State for React (useSyncExternalStore) ────────────── */

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };
  readonly getState = () => this.state;

  private update(patch: Partial<StageState>) {
    const changed = (Object.keys(patch) as (keyof StageState)[]).some((k) => patch[k] !== this.state[k]);
    if (!changed) return;
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((l) => l());
  }

  /** Where one-shot modifiers for the next click come from (the key bar). */
  setModifierSource(take: () => Mod[]) {
    this.takeModifiers = take;
  }

  /* ── Lifecycle ─────────────────────────────────────────── */

  /** Start showing the PC in these elements. Returns a function that stops everything. */
  attach(el: StageElements): () => void {
    this.el = el;
    const { surface } = el;
    const abort = new AbortController();
    const on = <K extends keyof HTMLElementEventMap>(type: K, handler: (e: HTMLElementEventMap[K]) => void) =>
      surface.addEventListener(type, handler, { signal: abort.signal, passive: false });

    on("pointerdown", (e) => this.touchDown(e));
    on("pointermove", (e) => {
      if (e.pointerType === "mouse") return;
      const p = this.toBox(e);
      this.placeRing(p);
      this.gestures.move(e.pointerId, p.x, p.y, e.timeStamp);
    });
    on("pointerup", (e) => {
      if (e.pointerType === "mouse") return;
      el.ring.classList.remove("visible");
      this.gestures.up(e.pointerId, e.timeStamp);
    });
    on("pointercancel", () => {
      el.ring.classList.remove("visible");
      this.gestures.cancel();
    });
    // Claim the touch: keeps the phone's keyboard open, stops faked mouse events after a tap, and
    // stops Chrome's own fling, which would swallow a button tap right after a swipe.
    on("touchstart", (e) => e.preventDefault());
    on("touchend", (e) => e.preventDefault());
    on("contextmenu", (e) => e.preventDefault());

    // A real mouse, when the remote is open on a computer or tablet.
    on("mousedown", (e) => {
      e.preventDefault();
      this.measure();
      this.control.moveToBoxPoint(this.toBox(e));
      const button = MOUSE_BUTTONS[e.button];
      if (button) this.control.button(button, true);
    });
    on("mousemove", (e) => {
      this.measure();
      this.control.moveToBoxPoint(this.toBox(e));
    });
    window.addEventListener("mouseup", (e) => {
      const button = MOUSE_BUTTONS[e.button];
      if (button) this.control.button(button, false);
    }, { signal: abort.signal });
    on("wheel", (e) => {
      e.preventDefault();
      this.measure();
      if (e.ctrlKey) this.control.zoom(this.control.view.zoom * Math.exp(-e.deltaY / 300), this.toBox(e));
      else this.control.scrollWheel(e.deltaX * WHEEL_UNITS_PER_PX, e.deltaY * WHEEL_UNITS_PER_PX);
    });

    const resize = new ResizeObserver(() => this.control.resize({ w: surface.clientWidth, h: surface.clientHeight }));
    resize.observe(surface);

    // Phones may switch sound off in the background; any touch brings it back.
    on("pointerup", () => {
      if (settingsStore.get().screenSound) this.sound.unlock();
    });

    let quality = settingsStore.get().streamQuality;
    let sound = settingsStore.get().screenSound;
    const stops = [
      () => abort.abort(),
      () => resize.disconnect(),
      ws.addMessageHandler((msg) => this.onMessage(msg)),
      ws.addBinaryHandler((data) => this.onBinary(data)),
      ws.addStatusHandler((status) => {
        if (status === "connected") {
          this.start();
        } else {
          // The PC releases everything itself when a phone drops off.
          this.gestures.cancel();
          this.control.releaseAll();
          this.stopVideo();
          this.update({ status: "offline" });
        }
      }),
      settingsStore.subscribe(() => {
        const next = settingsStore.get();
        if (next.screenSound !== sound) {
          sound = next.screenSound;
          if (sound) this.startSound();
          else this.stopSound();
        }
        if (next.streamQuality !== quality) {
          quality = next.streamQuality;
          this.startStream();
        }
      }),
    ];
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") this.live?.resume();
    }, { signal: abort.signal });
    if (ws.connected) this.start();
    else this.update({ status: "offline" });

    return () => {
      this.gestures.cancel();
      this.control.releaseAll();
      this.stopVideo();
      clearTimeout(this.pointerTimer);
      ws.send({ type: "stop_screen_stream" });
      if (sound) ws.send({ type: "stop_sound" });
      this.sound.close();
      stops.forEach((stop) => stop());
      cancelAnimationFrame(this.raf);
      this.raf = 0;
      this.streamId = null;
      this.el = null;
    };
  }

  selectMonitor(index: number) {
    if (index === this.state.monitor) return;
    this.control.releaseAll();
    this.control.resetView();
    this.update({ monitor: index });
    this.startStream();
  }

  private start() {
    this.update({ status: "loading" });
    ws.send({ type: "get_monitors" });
    this.startStream();
    if (settingsStore.get().screenSound) this.startSound();
  }

  private startSound() {
    this.sound.unlock();
    ws.send({ type: "start_sound" });
  }

  private stopSound() {
    this.sound.close();
    ws.send({ type: "stop_sound" });
  }

  private startStream(wantVideo = videoSupported()) {
    this.stopVideo();
    this.wantVideo = wantVideo;
    // Frames still on their way from the previous stream are dropped until screen_info arrives.
    this.streamId = null;
    this.videoRetries = 0;
    clearTimeout(this.pointerTimer);
    this.shapes.clear();
    ws.send({
      type: "start_screen_stream",
      monitor_index: this.state.monitor,
      quality: settingsStore.get().streamQuality,
    });
  }

  /* ── Live video ────────────────────────────────────────── */

  /** The picture stays as it is until something newer is drawn. */
  private stopVideo() {
    clearTimeout(this.videoRetry);
    this.live?.stop();
    this.live = null;
  }

  private startVideo(streamId: number) {
    if (!this.el) return;
    let worked = false;
    this.live = new LiveVideo(this.el.video, {
      offer: (sdp) => ws.send({ type: "video_offer", stream_id: streamId, sdp }),
      playing: () => {
        worked = true;
        this.videoRetries = 0;
        this.showing("video");
      },
      failed: (reason) => {
        console.info("[screen] no live video:", reason);
        this.live = null;
        if (!worked) {
          // The images never stopped, so this can go on behind them.
          if (this.videoRetries >= MAX_VIDEO_RETRIES) return;
          const wait = FIRST_VIDEO_RETRY_MS * 2 ** this.videoRetries++;
          this.videoRetry = setTimeout(() => this.startVideo(streamId), wait);
          return;
        }
        // While video plays, JPEG frames aren't acknowledged, so the PC has stopped sending them.
        // A new stream brings the current picture at once.
        this.startStream(false);
        this.videoRetry = setTimeout(() => this.startStream(), VIDEO_RETRY_MS);
      },
    });
  }

  private showing(what: "video" | "images") {
    if (!this.el) return;
    // The video lies underneath and is never hidden itself: browsers may not play it then.
    this.el.screen.style.visibility = what === "video" ? "hidden" : "visible";
    this.update({ status: "live", video: what === "video" });
  }

  /* ── Messages from the PC ──────────────────────────────── */

  private onMessage(msg: ServerMessage) {
    switch (msg.type) {
      case "monitors_list":
        this.update({ monitors: msg.monitors ?? [] });
        break;
      case "screen_info":
        this.streamId = msg.stream_id;
        this.control.setContent({ w: msg.width || 1920, h: msg.height || 1080 });
        // The PC falls back to an existing monitor if ours was unplugged.
        this.update({ monitor: msg.monitor_index });
        if (this.wantVideo) this.startVideo(msg.stream_id);
        break;
      case "stream_ended":
        if (msg.stream_id === this.streamId) this.start();
        break;
      case "video_answer":
        if (msg.stream_id === this.streamId) this.live?.answer(msg.sdp);
        break;
      case "video_failed":
        if (msg.stream_id === this.streamId) this.live?.abandon("the PC can't send it");
        break;
      case "screen_blocked":
        if (msg.stream_id === this.streamId) this.update({ status: msg.blocked ? "blocked" : "live" });
        break;
      case "cursor":
        this.shapeId = msg.shape;
        this.placePointer(msg.x, msg.y, msg.visible);
        break;
    }
  }

  private placePointer(x: number, y: number, visible: boolean) {
    clearTimeout(this.pointerTimer);
    if (!this.control.serverPointer(x, y, visible)) {
      this.pointerTimer = setTimeout(() => this.placePointer(x, y, visible), LOCAL_POINTER_MS);
    }
  }

  private onBinary(data: ArrayBuffer) {
    if (this.sound.play(data)) return;
    const shape = parseCursorShape(data);
    if (shape) {
      this.shapes.set(shape.id, shape);
      this.redraw();
      return;
    }
    const frame = parseFrame(data);
    if (!frame || frame.streamId !== this.streamId) return;
    const seq = ++this.received;
    decodeFrame(frame.jpeg)
      .then((decoded) => {
        // Frames can finish decoding out of order; never draw an older one over a newer one.
        if (seq > this.drawn && frame.streamId === this.streamId && !this.live?.playing) {
          this.drawn = seq;
          this.paint(decoded);
        }
        releaseFrame(decoded);
      })
      .catch(() => { /* corrupt frame: skip it */ })
      // The PC sends the next frame only after this ack, so ack even if decoding fails, but not
      // once video has taken over.
      .finally(() => {
        if (!this.live?.playing) ws.send({ type: "frame_ack", stream_id: frame.streamId });
      });
  }

  private paint(frame: DecodedFrame) {
    const canvas = this.el?.screen;
    if (!canvas) return;
    const [width, height] = frame instanceof HTMLImageElement
      ? [frame.naturalWidth, frame.naturalHeight]
      : [frame.width, frame.height];
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    canvas.getContext("2d")?.drawImage(frame, 0, 0);
    this.showing("images");
  }

  /* ── Touch ─────────────────────────────────────────────── */

  private measure() {
    if (this.el) this.rect = this.el.surface.getBoundingClientRect();
  }

  private toBox(e: MouseEvent) {
    return { x: e.clientX - this.rect.left, y: e.clientY - this.rect.top };
  }

  private touchDown(e: PointerEvent) {
    if (e.pointerType === "mouse" || !this.el) return;
    this.measure();
    try {
      this.el.surface.setPointerCapture(e.pointerId);
    } catch {
      // The finger is already gone; its pointerup still arrives.
    }
    const p = this.toBox(e);
    this.placeRing(p);
    this.gestures.down(e.pointerId, p.x, p.y, e.timeStamp);
  }

  private placeRing(p: { x: number; y: number }) {
    if (this.el) this.el.ring.style.translate = `${p.x}px ${p.y}px`;
  }

  /* ── Drawing ───────────────────────────────────────────── */

  private redraw() {
    if (!this.raf) {
      this.lastTick = performance.now();
      this.raf = requestAnimationFrame((t) => this.frame(t));
    }
  }

  private frame(time: number) {
    this.raf = 0;
    if (!this.el) return;
    if (this.control.animating) {
      this.control.tick(Math.min(50, Math.max(1, time - this.lastTick)));
      this.redraw();
      this.lastTick = time;
    }
    const { view, box, content } = this.control;
    const scale = viewScale(view, box, content);
    for (const picture of [this.el.screen, this.el.video]) {
      picture.style.width = `${content.w}px`;
      picture.style.height = `${content.h}px`;
      picture.style.transform = `translate(${view.x}px, ${view.y}px) scale(${scale})`;
    }
    this.drawPointer(scale);
    this.update({ zoom: Math.round(view.zoom * 10) / 10, maxZoom: Math.floor(maxZoom(box, content)) });
  }

  private drawPointer(scale: number) {
    const canvas = this.el!.pointer;
    const at = this.control.pointerInBox();
    canvas.style.display = at ? "block" : "none";
    if (!at) return;
    const shape = this.shapes.get(this.shapeId) ?? this.drawnShape ?? defaultPointer();
    if (shape !== this.drawnShape || canvas.width !== shape.width) {
      this.drawnShape = shape;
      canvas.width = shape.width;
      canvas.height = shape.height;
      const g = canvas.getContext("2d");
      if ("image" in shape) g?.drawImage(shape.image as HTMLCanvasElement, 0, 0);
      else g?.putImageData(new ImageData(shape.rgba, shape.width, shape.height), 0, 0);
    }
    const size = Math.max(scale, MIN_POINTER_PX / shape.height);
    canvas.style.transform =
      `translate(${at.x - shape.hotX * size}px, ${at.y - shape.hotY * size}px) scale(${size})`;
  }
}
