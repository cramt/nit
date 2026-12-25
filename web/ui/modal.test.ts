import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { Glob } from "bun";

// The review's keys stop only for a popup marked data-modal (commands/keyboard.tsx): Base UI
// gives popovers and toasts role=dialog too, so the role can't say which ones take the page.
test("every dialog popup nit draws is marked data-modal, so the review's keys stop under it", () => {
  const root = join(import.meta.dir, "..");
  const unmarked: string[] = [];
  for (const path of new Glob("**/*.tsx").scanSync(root)) {
    const source = readFileSync(join(root, path), "utf8");
    for (const match of source.matchAll(/<(?:Dialog|AlertDialog|Drawer)\.Popup\b[^>]*>/g))
      if (!/\bdata-modal\b/.test(match[0])) unmarked.push(path);
  }
  expect(unmarked).toEqual([]);
});
