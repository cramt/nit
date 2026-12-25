import {
  detectPlatform,
  formatForDisplay,
  type Hotkey,
  type HotkeyChord,
  type HotkeySequence,
} from "@tanstack/react-hotkeys";

/**
 * nit writes a key the way you press it: "c", "C" for ⇧C, "Mod+z", "Esc", and a space for a
 * sequence ("g d"). These turn that into TanStack Hotkeys' form, and into the label nit shows.
 */

/** One step in the library's form: a bare capital is ⇧ and the letter, a letter after a modifier is its capital. */
export function toChord(k: string): HotkeyChord {
  const parts = k.split("+");
  const key = parts.pop() ?? k;
  if (!parts.length && /^[A-Z]$/.test(key)) return `Shift+${key}` as HotkeyChord;
  const name = key === "Esc" ? "Escape" : key.length === 1 ? key.toUpperCase() : key;
  return (parts.length ? `${parts.join("+")}+${name}` : name) as HotkeyChord;
}

/** A key in the library's form; a space makes a sequence. */
export function toHotkey(k: string): Hotkey {
  if (k.includes(" ")) return k.split(" ").map(toChord) as HotkeySequence;
  return toChord(k);
}

/** Back from the library's form to nit's: "Shift+C" is "C", "Mod+J" is "Mod+j", a sequence joins with a space. */
export function fromHotkey(h: Hotkey): string {
  if (Array.isArray(h)) return h.map((step) => fromHotkey(step as HotkeyChord)).join(" ");
  const parts = String(h).split("+");
  const key = parts.pop() ?? "";
  if (parts.length === 1 && parts[0] === "Shift" && /^[A-Z]$/.test(key)) return key;
  const name = /^[A-Z]$/.test(key) ? key.toLowerCase() : key;
  return [...parts, name].join("+");
}

const mac = detectPlatform() === "mac";

/**
 * How a key reads: ⇧⌘F on a Mac, Ctrl+Shift+F elsewhere, from the library's formatter. A bare
 * letter stays lowercase, as you press it, and a sequence keeps its space ("g d").
 */
export function keyLabel(k: string) {
  return keyLabelFor(k, mac);
}

/** keyLabel for a Mac or not, whatever runs it: the docs site is built for a Mac. */
export function keyLabelFor(k: string, onMac: boolean) {
  const options = onMac ? ({ platform: "mac", separatorToken: "" } as const) : {};
  return k
    .split(" ")
    .map((step) => (/^[a-z]$/.test(step) ? step : formatForDisplay(toChord(step), options)))
    .join(" ");
}

/**
 * Whether a keydown is the key `k`, as nit writes one ("y", "C" for ⇧C, "Mod+Enter", "Backspace").
 * For a screen that takes an action's key itself while the review's own keys are off: it reads
 * the key the action has now, so a key you changed is the one that works there too. A sequence
 * ("g d") is never one keydown.
 */
export function isKey(
  e: { key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean },
  k: string,
) {
  if (k.includes(" ")) return false;
  const parts = k.split("+");
  const key = parts.pop() ?? "";
  const letter = /^[A-Za-z]$/.test(key);
  const shift = parts.includes("Shift") || (parts.length === 0 && /^[A-Z]$/.test(key));
  if ((e.metaKey || e.ctrlKey) !== parts.includes("Mod") || e.altKey !== parts.includes("Alt")) return false;
  // A symbol's own Shift is part of typing it ("?" is ⇧/): only letters and named keys check it.
  if ((letter || key.length > 1) && e.shiftKey !== shift) return false;
  const name = key === "Esc" ? "Escape" : key;
  return letter ? e.key.toLowerCase() === name.toLowerCase() : e.key === name;
}
