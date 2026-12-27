import { test } from "node:test";
import assert from "node:assert/strict";
import { diffTyped, physicalKeyCommand, type KeyLike } from "./typing.ts";

test("typing, deleting and autocorrect become backspaces and text", () => {
  assert.deepEqual(diffTyped("", "h"), { backspaces: 0, added: "h" });
  assert.deepEqual(diffTyped("hello", "hell"), { backspaces: 1, added: "" });
  assert.deepEqual(diffTyped("I saw teh", "I saw the "), { backspaces: 2, added: "he " });
  assert.deepEqual(diffTyped("same", "same"), { backspaces: 0, added: "" });
});

test("an emoji is one character", () => {
  assert.deepEqual(diffTyped("a😀", "a"), { backspaces: 1, added: "" });
  // These two share their first UTF-16 unit; splitting it would send garbage.
  assert.deepEqual(diffTyped("😀", "😁"), { backspaces: 1, added: "😁" });
});

const press = (key: string, extra: Partial<KeyLike> = {}) =>
  physicalKeyCommand({ key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...extra });

test("printable keys are typed as text, including shifted ones", () => {
  assert.deepEqual(press("a"), { type: "text", text: "a" });
  assert.deepEqual(press("A", { shiftKey: true }), { type: "text", text: "A" });
  assert.deepEqual(press("+", { shiftKey: true }), { type: "text", text: "+" });
  assert.deepEqual(press("@", { ctrlKey: true, altKey: true, altGraph: true }), { type: "text", text: "@" });
});

test("shortcuts and named keys keep their modifiers", () => {
  assert.deepEqual(press("c", { ctrlKey: true }), { type: "key_press", key: "ctrl+c" });
  assert.deepEqual(press("Z", { ctrlKey: true, shiftKey: true }), { type: "key_press", key: "ctrl+shift+z" });
  assert.deepEqual(press("ArrowLeft", { shiftKey: true }), { type: "key_press", key: "shift+left" });
  assert.deepEqual(press("F11"), { type: "key_press", key: "f11" });
  assert.deepEqual(press(" ", { ctrlKey: true }), { type: "key_press", key: "ctrl+space" });
  assert.deepEqual(press("+", { ctrlKey: true }), { type: "key_press", key: "ctrl++" });
});

test("modifiers alone and unknown keys send nothing", () => {
  for (const key of ["Shift", "Control", "Dead", "Unidentified", "F13"]) assert.equal(press(key), null, key);
});
