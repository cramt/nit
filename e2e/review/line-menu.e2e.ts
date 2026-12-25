import { expect, newLine, test } from "../test.ts";

// cart.ts changes the line that calls total; price.ts, where total is defined, is not in the review.
const base = {
  "price.ts": "export function total(n: number) {\n  return n * 2;\n}\n",
  "cart.ts": 'import { total } from "./price";\n\nexport const sum = total(1);\n',
};
const feat = { ...base, "cart.ts": 'import { total } from "./price";\n\nexport const sum = total(2);\n' };

test("right-clicking a name offers its lookups first, and Go to definition opens the file it is in", async ({
  shop,
  screen,
  browser,
}) => {
  await shop.open(base, feat);
  await screen.getByRole("treeitem", { name: "cart.ts" }).click();
  await newLine(browser, 3).getByText("total", { exact: true }).secondaryTap();

  const menu = screen.getByRole("menu");
  await expect(menu.getByRole("menuitem").first()).toHaveText(/^Go to definition of total/);
  await menu.getByRole("menuitem", { name: /^Go to definition of total/ }).click();

  await expect(screen.getByText("Not in this review")).toBeVisible();
  await expect(screen.getByRole("navigation", { name: "File path" })).toContainText("price.ts");
  await expect(menu).toBeHidden();
});

test("a file outside the review has the menu too, without what writes to the review", async ({
  shop,
  screen,
  browser,
}) => {
  await shop.open(base, feat);
  await screen.getByRole("treeitem", { name: "cart.ts" }).click();
  await newLine(browser, 3).getByText("total", { exact: true }).secondaryTap();
  await screen.getByRole("menuitem", { name: /^Go to definition of total/ }).click();
  await expect(screen.getByText("Not in this review")).toBeVisible();

  await browser.locator('[data-line="1"]').getByText("total", { exact: true }).secondaryTap();
  const menu = screen.getByRole("menu");
  await expect(menu.getByRole("menuitem", { name: /^Find references/ })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: /^Go back/ })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: /^Comment/ })).toHaveCount(0);

  await browser.keyboard.press("Escape");
  await expect(menu).toBeHidden();
});

test("Shift+F10 opens the cursor line's menu on screen, and a click outside closes it", async ({
  shop,
  screen,
  browser,
}) => {
  await shop.open(base, feat);
  await screen.getByRole("treeitem", { name: "cart.ts" }).click();
  await newLine(browser, 3).click();
  await browser.keyboard.press("Shift+F10");

  const menu = screen.getByRole("menu");
  await expect(menu.getByRole("menuitem", { name: /^Comment/ })).toBeVisible();
  const box = (await menu.boundingBox())!;
  const view = await browser.evaluate(() => ({ width: innerWidth, height: innerHeight }));
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(view.width);
  expect(box.y + box.height).toBeLessThanOrEqual(view.height);

  await browser.mouse.move(view.width - 20, view.height - 20);
  await browser.mouse.down();
  await browser.mouse.up();
  await expect(menu).toBeHidden();
});

test("Shift-right-click leaves the browser's own menu", async ({ shop, screen, browser }) => {
  await shop.open(base, feat);
  await screen.getByRole("treeitem", { name: "cart.ts" }).click();
  await newLine(browser, 3).secondaryTap({ modifiers: ["Shift"] });
  await expect(screen.getByRole("menu")).toHaveCount(0);
  await newLine(browser, 3).secondaryTap();
  await expect(screen.getByRole("menu")).toBeVisible();
});
