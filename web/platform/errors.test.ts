import { expect, test } from "bun:test";
import { isUnreachable } from "./errors";

test("nit not answering is told from the page breaking", () => {
  for (const said of [
    "Failed to fetch", // Chrome
    "NetworkError when attempting to fetch resource.", // Firefox
    "Load failed", // Safari
    "Failed to fetch dynamically imported module: http://nit.localhost:5486/assets/App.js",
    "error loading dynamically imported module: http://nit.localhost:5486/assets/App.js",
    "Importing a module script failed.",
  ])
    expect(isUnreachable(new TypeError(said))).toBe(true);
  expect(isUnreachable(new TypeError("Cannot read properties of undefined (reading 'name')"))).toBe(false);
  expect(isUnreachable(new Error("computeEstimatedDiffHeights: trailing context mismatch"))).toBe(false);
});
