import { test } from "node:test";
import assert from "node:assert/strict";
import { installPlatform, shouldShowInstallHint } from "./install.ts";

const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
const IPAD_DESKTOP_MODE = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
const ANDROID = "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

test("installPlatform recognises iPhone, iPad and Android", () => {
  assert.equal(installPlatform(IPHONE, 5), "ios");
  assert.equal(installPlatform(IPAD_DESKTOP_MODE, 5), "ios", "iPads report a Mac but have touch");
  assert.equal(installPlatform(ANDROID, 5), "android");
});

test("installPlatform ignores desktops", () => {
  assert.equal(installPlatform(WINDOWS, 0), null);
  assert.equal(installPlatform(IPAD_DESKTOP_MODE, 0), null, "a real Mac has no touch points");
});

test("the tip shows on phones that haven't installed or dismissed it", () => {
  assert.equal(shouldShowInstallHint({ platform: "ios", standalone: false, dismissed: false }), true);
  assert.equal(shouldShowInstallHint({ platform: "ios", standalone: true, dismissed: false }), false);
  assert.equal(shouldShowInstallHint({ platform: "android", standalone: false, dismissed: true }), false);
  assert.equal(shouldShowInstallHint({ platform: null, standalone: false, dismissed: false }), false);
});
