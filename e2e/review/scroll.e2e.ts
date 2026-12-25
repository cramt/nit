import type { Browser } from "@e2e-dev/web";
import type { Screen } from "e2e";
import { expect, lines, newLine, type Shop, test } from "../test.ts";

/** A review of two long files, on the second, picked with j as you would from the file list. */
async function onSecondFile(shop: Shop, screen: Screen, browser: Browser) {
  await shop.open({ "a.ts": "x\n", "b.ts": "y\n" }, { "a.ts": lines(400), "b.ts": lines(400) });
  await browser.keyboard.press("j");
  await expect(screen.getByRole("navigation", { name: "File path" })).toContainText("b.ts");
  await expect(newLine(browser, 1)).toBeVisible();
}

const scroller = (browser: Browser) =>
  browser.evaluate(() => {
    const s = document.querySelector("[data-diff-scroll]")!;
    const box = s.getBoundingClientRect();
    return { top: s.scrollTop, height: s.clientHeight, from: box.top, to: box.bottom };
  });

test("on a Mac, after j, Ctrl+F and Ctrl+B page through the diff, and Ctrl+D and Ctrl+U go half a page", async ({
  shop,
  screen,
  browser,
}) => {
  // The page asks the browser which system it is on, so this runs the same on Linux.
  await browser.addInitScript(() => Object.defineProperty(navigator, "platform", { get: () => "MacIntel" }));
  await onSecondFile(shop, screen, browser);
  const top = async () => (await scroller(browser)).top;
  const { height } = await scroller(browser);

  await browser.keyboard.press("Control+f");
  await expect.poll(top).toBeGreaterThan(height * 0.7);
  expect(await top()).toBeLessThan(height);
  await browser.keyboard.press("Control+b");
  await expect.poll(top).toBe(0);

  await browser.keyboard.press("Control+d");
  await expect.poll(top).toBeGreaterThan(height * 0.3);
  expect(await top()).toBeLessThan(height * 0.6);
  await browser.keyboard.press("Control+u");
  await expect.poll(top).toBe(0);
});

test("Space and Page Down page the diff too, and ↓ goes on from the code you paged to", async ({
  shop,
  screen,
  browser,
}) => {
  await onSecondFile(shop, screen, browser);
  const top = async () => (await scroller(browser)).top;
  const { height } = await scroller(browser);

  await browser.keyboard.press("Space");
  await expect.poll(top).toBeGreaterThan(height * 0.7);
  await browser.keyboard.press("Shift+Space");
  await expect.poll(top).toBe(0);

  await browser.keyboard.press("PageDown");
  await browser.keyboard.press("PageDown");
  await expect.poll(top).toBeGreaterThan(height * 1.4);
  const paged = await top();
  await browser.keyboard.press("ArrowDown");
  // The line ↓ lands on is in sight: the diff didn't go back up to where the cursor was before.
  const line = browser.locator("[data-additions] [data-line][data-selected-line]");
  await expect(line).toBeVisible();
  const box = (await line.boundingBox())!;
  const view = await scroller(browser);
  expect(box.y).toBeGreaterThan(view.from);
  expect(box.y + box.height).toBeLessThan(view.to);
  expect(await top()).toBe(paged);
});

test("after scrolling with the mouse, Space goes on from the code on screen, not back to the cursor", async ({
  shop,
  screen,
  browser,
}) => {
  await onSecondFile(shop, screen, browser);
  const top = async () => (await scroller(browser)).top;
  const { height, from } = await scroller(browser);
  await browser.mouse.move(700, from + height / 2);
  await browser.mouse.wheel(0, 2000);
  await expect.poll(top).toBeGreaterThan(1500);
  const wheeled = await top();

  await browser.keyboard.press("Space");
  await expect.poll(top).toBeGreaterThan(wheeled + height * 0.7);
});

test("Space and Shift+Space page a file opened outside the review", async ({ shop, screen, browser }) => {
  await shop.open({ "long.ts": lines(400), "a.ts": "x\n" }, { "long.ts": lines(400), "a.ts": "y\n" });
  const url = new URL(await browser.url());
  url.search = "?open=long.ts";
  await browser.goto(url.toString());
  await expect(screen.getByRole("navigation", { name: "File path" })).toContainText("long.ts");
  await expect(browser.locator('[data-line="1"]')).toBeVisible();
  const top = async () => (await scroller(browser)).top;
  const { height } = await scroller(browser);

  await browser.keyboard.press("Space");
  await expect.poll(top).toBeGreaterThan(height * 0.7);
  await browser.keyboard.press("Shift+Space");
  await expect.poll(top).toBe(0);
});

test("lines added above what you read leave it where it was on screen, though the cursor and the comment in focus are elsewhere", async ({
  shop,
  screen,
  browser,
}) => {
  const changed = (n: number) => (n % 5 ? `line ${n}` : `line ${n} changed`);
  const repo = await shop.open({ "long.ts": lines(400) }, { "long.ts": lines(400, changed) });
  await expect(newLine(browser, 1)).toBeVisible();
  await browser.keyboard.press("c");
  await browser.keyboard.type("Why every fifth?");
  await browser.keyboard.press("ControlOrMeta+Enter");
  await expect(screen.getByRole("button", { name: /^Add to review/ })).toBeHidden();
  await expect(screen.getByText("Why every fifth?").first()).toBeVisible();
  const { height, from } = await scroller(browser);
  await browser.mouse.move(700, from + height / 2);
  await browser.mouse.wheel(0, 3000);
  await expect.poll(async () => (await scroller(browser)).top).toBeGreaterThan(2500);
  /** Where the row of an old line is on screen: its number is the same before and after. */
  const placeOf = (line: number) =>
    browser.evaluate((line) => {
      const row = document
        .querySelector("diffs-container")
        ?.shadowRoot?.querySelector(`[data-deletions] [data-line="${line}"]`);
      return row ? Math.round(row.getBoundingClientRect().top) : null;
    }, line);
  const { top } = await scroller(browser);
  const lineHeight = 21;
  const reading = Math.round((top + height / 2) / lineHeight);
  await expect.poll(() => placeOf(reading)).not.toBe(null);
  const before = await placeOf(reading);

  repo.write({ "long.ts": `${lines(20, (n) => `new ${n}`)}${lines(400, changed)}` });
  await browser.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await expect(screen.getByText("+100").first()).toBeVisible();
  await expect.poll(() => placeOf(reading)).toBe(before);
});
