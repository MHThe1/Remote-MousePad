import { test } from "node:test";
import assert from "node:assert/strict";
import { buildWsUrl, keyFromHash, pageUrlWithKey } from "./pairing.ts";

test("keyFromHash reads the k parameter from the QR link fragment", () => {
  assert.equal(keyFromHash("#k=a1b2-c3d4-e5f6-0718"), "a1b2-c3d4-e5f6-0718");
  assert.equal(keyFromHash("#x=1&k=abcd"), "abcd");
  assert.equal(keyFromHash("#k=ab%2Dcd"), "ab-cd");
});

test("keyFromHash returns null when there is no key", () => {
  assert.equal(keyFromHash(""), null);
  assert.equal(keyFromHash("#"), null);
  assert.equal(keyFromHash("#k="), null);
  assert.equal(keyFromHash("#other=1"), null);
});

test("buildWsUrl adds the key as a query parameter", () => {
  assert.equal(
    buildWsUrl("ws://192.168.1.5:9001", "a1b2-c3d4"),
    "ws://192.168.1.5:9001/?key=a1b2-c3d4",
  );
});

test("buildWsUrl trims whitespace and replaces an existing key", () => {
  assert.equal(
    buildWsUrl("  ws://pc.local:9001/?key=old ", " new "),
    "ws://pc.local:9001/?key=new",
  );
});

test("buildWsUrl rejects addresses that are not ws:// or wss:// URLs", () => {
  assert.equal(buildWsUrl("192.168.1.5:9001", "k"), null);
  assert.equal(buildWsUrl("http://192.168.1.5:9000", "k"), null);
  assert.equal(buildWsUrl("", "k"), null);
});

test("pageUrlWithKey keeps the key in the address so a home screen icon stays paired", () => {
  assert.equal(pageUrlWithKey("/", "a1b2-c3d4"), "/?k=a1b2-c3d4");
});
