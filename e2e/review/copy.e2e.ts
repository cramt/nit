import { expect, lines, newLine, test } from "../test.ts";

test("copying lines dragged past the bottom of the screen copies every one, in order", async ({ shop, browser }) => {
  await shop.open({ "total.ts": lines(300) }, { "total.ts": lines(300, (n) => `line ${n} changed`) });
  const from = (await newLine(browser, 3).boundingBox())!;

  await browser.mouse.move(from.x + 40, from.y + from.height / 2);
  await browser.mouse.down();
  await browser.mouse.move(from.x + 60, from.y + from.height * 2);
  // The rows above scroll away, and the diff draws the ones it reaches. Line 191 comes up to the
  // middle of the screen, since a drag held near an edge keeps scrolling; each turn of the wheel
  // lands before the next.
  const line191 = newLine(browser, 191);
  const scrolled = () => browser.evaluate(() => document.querySelector("[data-diff-scroll]")!.scrollTop);
  while (!(await line191.isVisible()) || (await line191.boundingBox())!.y > 450) {
    const before = await scrolled();
    await browser.mouse.wheel(0, 300);
    await expect.poll(scrolled).toBeGreaterThan(before);
  }
  const to = (await line191.boundingBox())!;
  await browser.mouse.move(to.x + 80, to.y + to.height / 2);
  await browser.mouse.up();
  await browser.keyboard.press("ControlOrMeta+c");

  const copied = (await browser.evaluate(() => navigator.clipboard.readText())).trimEnd().split("\n");
  expect(copied).toHaveLength(189);
  expect(copied[0]).toContain("line 3 changed");
  expect(copied.at(-1)).toContain("line 191 changed");
});
