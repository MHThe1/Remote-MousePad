import { beforeEach, mock, test } from "node:test";
import assert from "node:assert/strict";
import { LiveVideo } from "./liveVideo.ts";

/** Just enough of RTCPeerConnection, driven by hand. */
class FakePeer {
  iceGatheringState = "new";
  connectionState = "new";
  localDescription: { sdp: string } | null = null;
  remote: string | null = null;
  closed = false;
  direction = "";
  ontrack: ((e: unknown) => void) | null = null;
  onconnectionstatechange: (() => void) | null = null;
  onicegatheringstatechange: (() => void) | null = null;
  addTransceiver(kind: string, init: { direction: string }) { this.direction = `${kind} ${init.direction}`; }
  async createOffer() { return { type: "offer", sdp: "offer without addresses" }; }
  async setLocalDescription() { this.localDescription = { sdp: "offer without addresses" }; }
  async setRemoteDescription(d: { sdp: string }) { this.remote = d.sdp; }
  close() { this.closed = true; }
  become(state: string) { this.connectionState = state; this.onconnectionstatechange?.(); }
  gathered() {
    this.iceGatheringState = "complete";
    this.localDescription = { sdp: "offer with addresses" };
    this.onicegatheringstatechange?.();
  }
}

let peer: FakePeer;
let log: string[];
let playError: Error | null;
let firstPicture: (() => void) | null;
const receiver = { jitterBufferTarget: null as number | null };

const video = {
  srcObject: null as unknown,
  play: () => (playError ? Promise.reject(playError) : Promise.resolve()),
  requestVideoFrameCallback: (cb: () => void) => { firstPicture = cb; return 1; },
  addEventListener: () => {},
  removeEventListener: () => {},
};

function start() {
  return new LiveVideo(
    video as never,
    {
      offer: (sdp) => log.push(`offer: ${sdp}`),
      playing: () => log.push("playing"),
      failed: (reason) => log.push(`failed: ${reason}`),
    },
    () => peer as never,
  );
}

const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };
const track = () => peer.ontrack?.({ receiver, streams: ["the stream"], track: {} });

beforeEach(() => {
  mock.timers.reset();
  mock.timers.enable({ apis: ["setTimeout"] });
  peer = new FakePeer();
  log = [];
  playError = null;
  firstPicture = null;
});

test("the offer waits for the phone's addresses", async () => {
  start();
  await settle();
  assert.deepEqual(log, []);
  peer.gathered();
  await settle();
  assert.deepEqual(log, ["offer: offer with addresses"]);
  assert.equal(peer.direction, "video recvonly");
});

test("the offer goes out anyway if gathering drags on", async () => {
  start();
  await settle();
  mock.timers.tick(700);
  await settle();
  assert.deepEqual(log, ["offer: offer without addresses"]);
});

test("it plays once the first picture is shown, without holding pictures back", async () => {
  const live = start();
  await settle();
  live.answer("the answer");
  track();
  assert.equal(peer.remote, "the answer");
  assert.equal(receiver.jitterBufferTarget, 0);
  assert.equal(live.playing, false);
  firstPicture!();
  assert.equal(live.playing, true);
  mock.timers.tick(60_000);
  assert.deepEqual(log, ["playing"]);
});

test("no picture in time counts as failed, once", async () => {
  start();
  await settle();
  mock.timers.tick(600);
  await settle();
  log = [];
  mock.timers.tick(20_000);
  peer.become("failed");
  assert.deepEqual(log, ["failed: no picture in time"]);
  assert.equal(peer.closed, true);
});

test("a short Wi-Fi hiccup is ridden out, a long one is not", async () => {
  start();
  track();
  firstPicture!();
  peer.become("connected");
  peer.become("disconnected");
  mock.timers.tick(2000);
  peer.become("connected");
  mock.timers.tick(5000);
  assert.deepEqual(log, ["playing"]);
  peer.become("disconnected");
  mock.timers.tick(3000);
  assert.deepEqual(log, ["playing", "failed: connection lost"]);
});

test("a phone that refuses to start video fails; other play errors don't matter", async () => {
  playError = Object.assign(new Error(), { name: "AbortError" });
  start();
  track();
  await settle();
  assert.deepEqual(log, []);
  playError = Object.assign(new Error(), { name: "NotAllowedError" });
  track();
  await settle();
  assert.deepEqual(log, ["failed: the phone doesn't allow video to start"]);
});

test("nothing is reported after stop", async () => {
  const live = start();
  await settle();
  live.stop();
  peer.gathered();
  await settle();
  mock.timers.tick(60_000);
  live.answer("late");
  assert.deepEqual(log, []);
  assert.equal(peer.closed, true);
  assert.equal(peer.remote, null);
});
