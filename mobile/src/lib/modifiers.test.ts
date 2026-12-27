import { test } from "node:test";
import assert from "node:assert/strict";
import {
  NO_MODS,
  clearOnce,
  composeKey,
  hasActiveMods,
  lockedMods,
  modifierCommands,
  nextModState,
  type ModMap,
} from "./modifiers.ts";

const mods = (overrides: Partial<ModMap>): ModMap => ({ ...NO_MODS, ...overrides });

test("tapping a modifier cycles off → once → locked → off", () => {
  assert.equal(nextModState("off"), "once");
  assert.equal(nextModState("once"), "locked");
  assert.equal(nextModState("locked"), "off");
});

test("composeKey prefixes one-shot modifiers", () => {
  assert.equal(composeKey("c", mods({ ctrl: "once" })), "ctrl+c");
  assert.equal(composeKey("t", mods({ ctrl: "once", shift: "once" })), "ctrl+shift+t");
  assert.equal(composeKey("+", mods({ ctrl: "once" })), "ctrl++");
});

test("composeKey does not repeat a modifier the key already has", () => {
  assert.equal(composeKey("ctrl+c", mods({ ctrl: "once", shift: "once" })), "shift+ctrl+c");
});

test("composeKey leaves out locked modifiers because the PC is already holding them", () => {
  assert.equal(composeKey("tab", mods({ alt: "locked" })), "tab");
});

test("composeKey leaves keys alone when no modifier is active", () => {
  assert.equal(composeKey("enter", NO_MODS), "enter");
});

test("clearOnce resets one-shot modifiers but keeps locked ones", () => {
  assert.deepEqual(
    clearOnce(mods({ ctrl: "once", alt: "locked" })),
    mods({ alt: "locked" }),
  );
});

test("hasActiveMods is true for once or locked modifiers", () => {
  assert.equal(hasActiveMods(NO_MODS), false);
  assert.equal(hasActiveMods(mods({ win: "once" })), true);
  assert.equal(hasActiveMods(mods({ shift: "locked" })), true);
});

test("locking a modifier holds it on the PC and unlocking releases it", () => {
  assert.deepEqual(modifierCommands("alt", "off", "once"), []);
  assert.deepEqual(modifierCommands("alt", "once", "locked"), [{ type: "key_down", key: "alt" }]);
  assert.deepEqual(modifierCommands("alt", "locked", "off"), [{ type: "key_up", key: "alt" }]);
});

test("lockedMods lists modifiers that must be released when leaving", () => {
  assert.deepEqual(lockedMods(mods({ ctrl: "locked", alt: "once", win: "locked" })), ["ctrl", "win"]);
});
