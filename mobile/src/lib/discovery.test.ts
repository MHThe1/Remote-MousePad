import { test } from "node:test";
import assert from "node:assert/strict";
import { chooseStartTarget, parseHello, scanForPcs, subnetHosts } from "./discovery.ts";

const hello = { app: "MouseRemote", version: "0.1.0", name: "DESKTOP-1", ws_port: 9001, key: "a1b2-c3d4-e5f6-0718" };

test("parseHello reads a MouseRemote PC's answer", () => {
  assert.deepEqual(parseHello(hello, "192.168.0.5"), {
    host: "192.168.0.5", name: "DESKTOP-1", wsPort: 9001, key: "a1b2-c3d4-e5f6-0718",
  });
});

test("parseHello ignores anything else", () => {
  assert.equal(parseHello({ ...hello, app: "Other" }, "h"), null);
  assert.equal(parseHello({ ...hello, key: 5 }, "h"), null);
  assert.equal(parseHello(null, "h"), null);
  assert.equal(parseHello("<html>", "h"), null);
});

test("subnetHosts lists every address in the PC's /24, this PC first", () => {
  const hosts = subnetHosts("192.168.0.155");
  assert.equal(hosts.length, 254);
  assert.equal(hosts[0], "192.168.0.155");
  assert.ok(hosts.includes("192.168.0.1") && hosts.includes("192.168.0.254"));
  assert.ok(!hosts.includes("192.168.0.0") && !hosts.includes("192.168.0.255"));
  assert.equal(new Set(hosts).size, 254);
});

test("subnetHosts only checks the page's own host when it isn't an IPv4 address", () => {
  assert.deepEqual(subnetHosts("mypc.local"), ["mypc.local"]);
});

test("scanForPcs finds the PCs that answer, reports them as found, and sorts by name", async () => {
  const answers: Record<string, unknown> = {
    "10.0.0.7": { ...hello, name: "Laptop" },
    "10.0.0.3": { ...hello, name: "Desktop" },
    "10.0.0.9": { app: "Something else" },
  };
  const seen: string[] = [];
  const pcs = await scanForPcs(["10.0.0.1", "10.0.0.3", "10.0.0.7", "10.0.0.9"], async (host) => {
    if (!(host in answers)) throw new Error("no answer");
    return answers[host];
  }, { concurrency: 2, onFound: (pc) => seen.push(pc.name) });
  assert.deepEqual(pcs.map((p) => p.name), ["Desktop", "Laptop"]);
  assert.deepEqual([...seen].sort(), ["Desktop", "Laptop"]);
});

test("scanForPcs never has more than `concurrency` requests open", async () => {
  let open = 0;
  let peak = 0;
  await scanForPcs(Array.from({ length: 20 }, (_, i) => `h${i}`), async () => {
    open++;
    peak = Math.max(peak, open);
    await new Promise((r) => setTimeout(r, 5));
    open--;
    throw new Error("nothing here");
  }, { concurrency: 4 });
  assert.equal(peak, 4);
});

const saved = { host: "192.168.0.20", name: "Laptop", wsPort: 9001, key: "saved-key" };

test("a fresh QR scan wins over everything", () => {
  assert.deepEqual(
    chooseStartTarget({ hashKey: "qr-key", queryKey: "old", saved, servingHost: "192.168.0.5" }),
    { host: "192.168.0.5", wsPort: 9001, key: "qr-key" },
  );
});

test("otherwise the PC used last time", () => {
  assert.equal(chooseStartTarget({ hashKey: null, queryKey: "icon-key", saved, servingHost: "192.168.0.5" }), saved);
});

test("otherwise the key in a home screen icon's address", () => {
  assert.deepEqual(
    chooseStartTarget({ hashKey: null, queryKey: "icon-key", saved: null, servingHost: "192.168.0.5" }),
    { host: "192.168.0.5", wsPort: 9001, key: "icon-key" },
  );
});

test("with nothing known, pair with the PC that served the page", () => {
  assert.equal(chooseStartTarget({ hashKey: null, queryKey: null, saved: null, servingHost: "192.168.0.5" }), null);
});
