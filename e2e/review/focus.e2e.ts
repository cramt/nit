import { expect, lines, test } from "../test.ts";

const base = { "total.ts": lines(40), "tax.ts": lines(20) };
const feat = {
  "total.ts": lines(40, (n) => (n === 1 ? "line 1 rounds" : n === 30 ? "line 30 rounds" : `line ${n}`)),
  "tax.ts": lines(20, (n) => (n === 5 ? "line 5 by region" : `line ${n}`)),
};

test("z puts the review in focus mode, n and j move through it, and Esc brings the panels back", async ({
  shop,
  screen,
  browser,
}) => {
  await shop.open(base, feat);
  await expect(screen.getByRole("treeitem", { name: "total.ts" })).toBeVisible();

  await browser.keyboard.press("z");
  await expect(screen.getByRole("navigation", { name: "Files" })).toBeVisible();
  await expect(screen.getByRole("treeitem", { name: "total.ts" })).toBeHidden();
  await expect(screen.getByRole("button", { name: /^Leave focus/ })).toBeVisible();
  await expect(screen.getByText("File 1 of 2")).toBeVisible();
  await expect(screen.getByText("Change 1 of 1")).toBeVisible();

  // tax.ts has one change: n goes on to the next file's first.
  await browser.keyboard.press("n");
  await expect(screen.getByText("File 2 of 2")).toBeVisible();
  await expect(screen.getByText("Change 1 of 2")).toBeVisible();
  await browser.keyboard.press("n");
  await expect(screen.getByText("Change 2 of 2")).toBeVisible();
  await browser.keyboard.press("j");
  await expect(screen.getByText("File 1 of 2")).toBeVisible();

  await browser.keyboard.press("Escape");
  await expect(screen.getByRole("button", { name: /^Leave focus/ })).toBeHidden();
  await expect(screen.getByRole("treeitem", { name: "total.ts" })).toBeVisible();
});
