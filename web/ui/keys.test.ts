import { expect, test } from "bun:test";
import { isKey } from "./keys";

const down = (key: string, mods: Partial<Record<"metaKey" | "ctrlKey" | "altKey" | "shiftKey", boolean>> = {}) => ({
  key,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});

test("a keydown is matched against a key as nit writes it", () => {
  expect(isKey(down("y"), "y")).toBe(true);
  // With a modifier held it is another key.
  expect(isKey(down("y", { metaKey: true }), "y")).toBe(false);
  expect(isKey(down("Y", { shiftKey: true }), "y")).toBe(false);
  // A bare capital is Shift and the letter.
  expect(isKey(down("C", { shiftKey: true }), "C")).toBe(true);
  expect(isKey(down("c"), "C")).toBe(false);
  // Mod is ⌘ on a Mac and Ctrl elsewhere; a letter after it is written lowercase.
  expect(isKey(down("Enter", { metaKey: true }), "Mod+Enter")).toBe(true);
  expect(isKey(down("Enter", { ctrlKey: true, shiftKey: true }), "Mod+Enter")).toBe(false);
  expect(isKey(down("A", { metaKey: true, shiftKey: true }), "Mod+Shift+a")).toBe(true);
  // A symbol is typed with whatever Shift its layout needs.
  expect(isKey(down("]"), "]")).toBe(true);
  expect(isKey(down("?", { shiftKey: true }), "?")).toBe(true);
  expect(isKey(down("Backspace"), "Backspace")).toBe(true);
  expect(isKey(down("Escape"), "Esc")).toBe(true);
  // A sequence is never one keydown.
  expect(isKey(down("g"), "g d")).toBe(false);
});
