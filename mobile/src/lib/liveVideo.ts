/**
 * Live video from the PC over WebRTC. One instance is one attempt: it either ends up playing or
 * fails, once. The caller carries the offer and answer over the WebSocket and keeps showing the
 * JPEG stream until `playing`.
 */

export interface LiveVideoEvents {
  /** Send this to the PC. */
  offer(sdp: string): void;
  /** The first picture is on screen. */
  playing(): void;
  /** It never started, or it broke off. Not called after `stop()`. */
  failed(reason: string): void;
}

/** Tries that show no picture by then are given up. */
const START_TIMEOUT_MS = 9000;
/** Local addresses are found almost at once; don't wait long for a straggler. */
const GATHER_TIMEOUT_MS = 600;
/** Wi-Fi hiccups heal by themselves within this time. */
const DISCONNECT_GRACE_MS = 2500;

type Receiver = RTCRtpReceiver & { jitterBufferTarget?: number | null; playoutDelayHint?: number };
type VideoElement = Pick<HTMLVideoElement, "srcObject" | "play" | "addEventListener" | "removeEventListener"> &
  Partial<Pick<HTMLVideoElement, "requestVideoFrameCallback">>;

export function videoSupported(): boolean {
  return typeof RTCPeerConnection === "function";
}

export class LiveVideo {
  private readonly peer: RTCPeerConnection;
  private readonly video: VideoElement;
  private readonly events: LiveVideoEvents;
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private grace: ReturnType<typeof setTimeout> | null = null;
  private done = false;
  private shown = false;

  constructor(video: VideoElement, events: LiveVideoEvents, createPeer = () => new RTCPeerConnection()) {
    this.video = video;
    this.events = events;
    this.peer = createPeer();
    this.after(START_TIMEOUT_MS, () => {
      if (!this.shown) this.fail("no picture in time");
    });
    this.peer.ontrack = (e) => this.show(e);
    this.peer.onconnectionstatechange = () => this.connectionChanged();
    this.offer().catch((e) => this.fail(String(e)));
  }

  get playing(): boolean {
    return this.shown && !this.done;
  }

  answer(sdp: string) {
    if (this.done) return;
    this.peer.setRemoteDescription({ type: "answer", sdp }).catch((e) => this.fail(String(e)));
  }

  /** The page came back to the front; phones may have paused the video meanwhile. */
  resume() {
    if (!this.done) this.play();
  }

  /** The last picture stays visible in the video element. */
  stop() {
    if (this.done) return;
    this.done = true;
    this.timers.forEach(clearTimeout);
    if (this.grace) clearTimeout(this.grace);
    this.video.removeEventListener("playing", this.onFirstPicture);
    this.peer.ontrack = null;
    this.peer.onconnectionstatechange = null;
    this.peer.close();
  }

  /** The PC gave up. */
  abandon(reason: string) {
    this.fail(reason);
  }

  private fail(reason: string) {
    if (this.done) return;
    this.stop();
    this.events.failed(reason);
  }

  private after(ms: number, run: () => void) {
    const timer = setTimeout(() => {
      this.timers.delete(timer);
      run();
    }, ms);
    this.timers.add(timer);
  }

  private async offer() {
    this.peer.addTransceiver("video", { direction: "recvonly" });
    await this.peer.setLocalDescription(await this.peer.createOffer());
    // The PC needs our addresses in the offer: it sends the first packet, which is what lets
    // our replies through its firewall.
    await new Promise<void>((resolve) => {
      if (this.peer.iceGatheringState === "complete") return resolve();
      this.peer.onicegatheringstatechange = () => {
        if (this.peer.iceGatheringState === "complete") resolve();
      };
      this.after(GATHER_TIMEOUT_MS, resolve);
    });
    const sdp = this.peer.localDescription?.sdp;
    if (!this.done && sdp) this.events.offer(sdp);
  }

  private show(e: RTCTrackEvent) {
    // Show pictures as they arrive; the default is to hold some back for smoothness.
    const receiver = e.receiver as Receiver;
    if ("jitterBufferTarget" in receiver) receiver.jitterBufferTarget = 0;
    if ("playoutDelayHint" in receiver) receiver.playoutDelayHint = 0;
    this.video.srcObject = e.streams[0] ?? new MediaStream([e.track]);
    if (this.video.requestVideoFrameCallback) this.video.requestVideoFrameCallback(this.onFirstPicture);
    else this.video.addEventListener("playing", this.onFirstPicture);
    this.play();
  }

  private play() {
    this.video.play().catch((e: unknown) => {
      // Refused, e.g. by an iPhone in Low Power Mode. Other errors only mean "not just yet".
      if ((e as Error)?.name === "NotAllowedError") this.fail("the phone doesn't allow video to start");
    });
  }

  private readonly onFirstPicture = () => {
    if (this.done || this.shown) return;
    this.shown = true;
    this.events.playing();
  };

  private connectionChanged() {
    const state = this.peer.connectionState;
    if (this.grace) clearTimeout(this.grace);
    this.grace = null;
    if (state === "failed" || state === "closed") {
      this.fail("connection " + state);
    } else if (state === "disconnected") {
      this.grace = setTimeout(() => this.fail("connection lost"), DISCONNECT_GRACE_MS);
    }
  }
}
