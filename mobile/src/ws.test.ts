import { test, mock, beforeEach, afterEach } from "node:test";
import assert from "node:assert/strict";
import { WSClient, CLOSE_UNAUTHORIZED, type ConnStatus, type SocketLike } from "./ws.ts";

/** Minimal stand-in for a browser WebSocket that the test drives by hand. */
class FakeSocket {
  readyState = 0;
  binaryType = "blob";
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onclose: ((ev: { code: number }) => void) | null = null;
  onmessage: ((ev: { data: string | ArrayBuffer }) => void) | null = null;
  onerror: (() => void) | null = null;
  readonly url: string;
  constructor(url: string) {
    this.url = url;
  }
  send(data: string) {
    this.sent.push(data);
  }
  close() {
    this.readyState = 3;
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  fail(code = 1006) {
    this.readyState = 3;
    this.onclose?.({ code });
  }
}

let sockets: FakeSocket[];
let statuses: [ConnStatus, ConnStatus][];
let client: WSClient;

beforeEach(() => {
  mock.timers.enable({ apis: ["setTimeout", "Date"] });
  sockets = [];
  statuses = [];
  client = new WSClient((url) => {
    const s = new FakeSocket(url);
    sockets.push(s);
    return s as unknown as SocketLike;
  });
  client.setStatusChangeHandler((status, previous) => statuses.push([status, previous]));
});

afterEach(() => {
  client.disconnect();
  mock.timers.reset();
});

const last = () => sockets[sockets.length - 1];

test("reports a lost connection once, not on every failed retry", () => {
  client.connect("ws://pc:9001/?key=k");
  last().open();
  last().fail();
  for (let i = 0; i < 5; i++) {
    mock.timers.tick(2000);
    last().fail();
  }
  assert.equal(sockets.length, 6, "kept retrying");
  assert.deepEqual(statuses, [
    ["connected", "connecting"],
    ["connecting", "connected"],
  ]);
});

test("close code 4001 means unauthorized and stops retrying", () => {
  client.connect("ws://pc:9001/?key=wrong");
  last().fail(CLOSE_UNAUTHORIZED);
  mock.timers.tick(10_000);
  assert.equal(sockets.length, 1);
  assert.equal(client.status, "unauthorized");
  assert.deepEqual(statuses, [["unauthorized", "connecting"]]);
});

test("reconnectNow retries immediately instead of waiting for the timer", () => {
  client.connect("ws://pc:9001/?key=k");
  last().fail();
  client.reconnectNow();
  assert.equal(sockets.length, 2);
  mock.timers.tick(2000);
  assert.equal(sockets.length, 2, "pending timer was cancelled");
});

test("reconnectNow does nothing while connected or unauthorized", () => {
  client.connect("ws://pc:9001/?key=k");
  last().open();
  client.reconnectNow();
  assert.equal(sockets.length, 1);
});

test("send only writes to an open socket", () => {
  client.connect("ws://pc:9001/?key=k");
  client.send({ type: "mouse_move", dx: 1, dy: 1 });
  assert.deepEqual(last().sent, []);
  last().open();
  client.send({ type: "mouse_move", dx: 1, dy: 1 });
  assert.deepEqual(last().sent, ['{"type":"mouse_move","dx":1,"dy":1}']);
});

test("messages are parsed and passed to handlers", () => {
  const received: unknown[] = [];
  client.addMessageHandler((msg) => received.push(msg));
  client.connect("ws://pc:9001/?key=k");
  last().open();
  last().onmessage?.({ data: '{"type":"clipboard_text","text":"hi"}' });
  assert.deepEqual(received, [{ type: "clipboard_text", text: "hi" }]);
});

test("binary messages go to binary handlers as ArrayBuffers, not to JSON handlers", () => {
  const json: unknown[] = [];
  const binary: ArrayBuffer[] = [];
  client.addMessageHandler((msg) => json.push(msg));
  client.addBinaryHandler((data) => binary.push(data));
  client.connect("ws://pc:9001/?key=k");
  assert.equal(last().binaryType, "arraybuffer");
  last().open();
  const frame = new Uint8Array([1, 0, 0, 0, 7, 0xff, 0xd8]).buffer;
  last().onmessage?.({ data: frame });
  assert.deepEqual(json, []);
  assert.equal(binary.length, 1);
  assert.equal(binary[0], frame);
});

test("removing a binary handler stops delivery", () => {
  const binary: ArrayBuffer[] = [];
  const remove = client.addBinaryHandler((data) => binary.push(data));
  client.connect("ws://pc:9001/?key=k");
  last().open();
  remove();
  last().onmessage?.({ data: new ArrayBuffer(4) });
  assert.equal(binary.length, 0);
});

test("panels hear about reconnects, until they stop listening", () => {
  const seen: ConnStatus[] = [];
  const remove = client.addStatusHandler((status) => seen.push(status));
  client.connect("ws://pc:9001/?key=k");
  last().open();
  last().fail();
  mock.timers.tick(2000);
  last().open();
  remove();
  last().fail();
  assert.deepEqual(seen, ["connected", "connecting", "connected"]);
});

/* ── A PC that vanishes without saying so (sleep, crash, cable out) ── */

const alive = () => last().onmessage?.({ data: '{"type":"alive"}' });

test("a PC that goes quiet counts as disconnected and is tried again at once", () => {
  client.connect("ws://pc:9001/?key=k");
  last().open();
  alive();
  mock.timers.tick(5000);
  alive();
  mock.timers.tick(7000);
  assert.equal(client.status, "connected");
  mock.timers.tick(1500);
  assert.equal(client.status, "connecting");
  assert.equal(sockets.length, 2);
  last().open();
  assert.equal(client.status, "connected");
});

test("anything the PC sends shows that it's there", () => {
  client.connect("ws://pc:9001/?key=k");
  last().open();
  alive();
  for (let i = 0; i < 10; i++) {
    mock.timers.tick(5000);
    last().onmessage?.({ data: new ArrayBuffer(8) });
  }
  assert.equal(sockets.length, 1);
});

test("older versions that never say they're alive may be quiet", () => {
  client.connect("ws://pc:9001/?key=k");
  last().open();
  last().onmessage?.({ data: '{"type":"windows_list","windows":[]}' });
  mock.timers.tick(60_000);
  assert.equal(client.status, "connected");
});

test("a phone that was asleep first gives the PC a chance to be heard", () => {
  client.connect("ws://pc:9001/?key=k");
  last().open();
  alive();
  mock.timers.setTime(Date.now() + 60_000); // timers didn't run meanwhile
  mock.timers.tick(1);
  assert.equal(client.status, "connected");
  alive();
  mock.timers.tick(7000);
  assert.equal(client.status, "connected");
});

test("an attempt that gets no answer is given up and repeated", () => {
  client.connect("ws://pc:9001/?key=k");
  mock.timers.tick(8000);
  assert.equal(sockets.length, 1);
  assert.equal(sockets[0].readyState, 3);
  mock.timers.tick(2000);
  assert.equal(sockets.length, 2);
});
