import { beforeEach, mock, test } from "node:test";
import assert from "node:assert/strict";
import { formatSize, Transfer, type TransferState } from "./transfer.ts";

let sent: object[];
let states: TransferState[];
let uploads: string[];
let broken: Set<string>;
let t: Transfer;

const file = (name: string) => ({ name }) as File;
const last = () => states.at(-1)!;
const settle = async () => { for (let i = 0; i < 20; i++) await Promise.resolve(); };

beforeEach(() => {
  mock.timers.reset();
  mock.timers.enable({ apis: ["setTimeout"] });
  sent = [];
  states = [];
  uploads = [];
  broken = new Set();
  t = new Transfer({
    send: (m) => sent.push(m),
    host: () => "192.168.1.5",
    upload: async (url, f, onProgress) => {
      uploads.push(`${f.name} to ${url}`);
      onProgress(0.5);
      if (broken.has(f.name)) throw new Error("network");
    },
    changed: (s) => states.push(s),
  });
});

test("files go up one by one, and the PC is told which arrived", async () => {
  broken.add("b.png");
  t.sendFiles([file("a.png"), file("b.png"), file("c.png")]);
  assert.deepEqual(sent, [{ type: "send_files", names: ["a.png", "b.png", "c.png"] }]);
  t.onMessage({ type: "upload_ready", port: 9000, tickets: ["1", "2", "3"] });
  await settle();
  assert.deepEqual(uploads, ["a.png", "b.png", "c.png"].map((n, i) => `${n} to http://192.168.1.5:9000/api/files/${i + 1}`));
  assert.ok(states.some((s) => s.kind === "sending" && s.index === 1 && s.progress === 0.5));
  assert.deepEqual(sent.at(-1), { type: "files_sent", tickets: ["1", "3"] });
  t.onMessage({ type: "files_saved", names: ["a.png", "c (1).png"] });
  assert.deepEqual(last(), { kind: "sent", names: ["a.png", "c (1).png"], failed: 1 });
});

test("files the PC didn't take count as failed", async () => {
  t.sendFiles([file("a"), file("b")]);
  t.onMessage({ type: "upload_ready", port: 9000, tickets: ["1"] });
  await settle();
  t.onMessage({ type: "files_saved", names: ["a"] });
  assert.deepEqual(last(), { kind: "sent", names: ["a"], failed: 1 });
});

test("copied files become links", () => {
  t.askForCopied();
  assert.deepEqual(sent, [{ type: "get_copied_files" }]);
  t.onMessage({ type: "copied_files", port: 9000, skipped: 1, files: [{ name: "a", size: 5, ticket: "77" }] });
  assert.deepEqual(last(), {
    kind: "copied", skipped: 1, files: [{ name: "a", size: 5, url: "http://192.168.1.5:9000/api/files/77" }],
  });
});

test("one thing at a time", () => {
  t.askForCopied();
  t.sendFiles([file("a")]);
  t.askForCopied();
  assert.equal(sent.length, 1);
});

test("no answer, or a lost connection, is reported and can be retried", async () => {
  t.askForCopied();
  mock.timers.tick(7000);
  assert.equal(last().kind, "failed");
  t.sendFiles([file("a")]);
  t.reset();
  assert.equal(last().kind, "failed");
  const count = states.length;
  t.reset();
  t.onMessage({ type: "upload_ready", port: 9000, tickets: ["1"] });
  await settle();
  assert.equal(states.length, count, "nothing going on, nothing reported");
  assert.deepEqual(uploads, []);
  t.askForCopied();
  assert.equal(last().kind, "asking");
});

test("sizes are readable", () => {
  assert.deepEqual([0, 5000, 300_000, 5_500_000, 3_000_000_000].map(formatSize), ["0.1 KB", "4.9 KB", "293 KB", "5.2 MB", "2.8 GB"]);
});
