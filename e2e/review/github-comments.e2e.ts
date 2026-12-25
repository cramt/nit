import { expect, lines, newLine, test } from "../test.ts";

// The pull request's newest commit is the one the review opened on; each test then commits three
// lines above line 20 here, as someone does who reviews with commits GitHub hasn't seen.
const total = lines(40);
const changed = lines(40, (n) => (n === 20 ? "line 20 rounds to cents" : `line ${n}`));
const threeAbove = lines(43, (n) => (n <= 3 ? `added ${n}` : n === 23 ? "line 20 rounds to cents" : `line ${n - 3}`));

test("a GitHub comment moves down with its line when commits here add lines above it", async ({
  shop,
  github,
  screen,
  browser,
}) => {
  const repo = shop.repo({ "total.ts": total }, { "total.ts": changed });
  github.threads.push({ id: "t1", path: "total.ts", line: 20, body: "Round this to cents" });
  await shop.review(repo);
  const thread = screen.getByRole("region", { name: "Review thread by ann" });
  await expect(thread).toBeVisible();

  repo.commit({ "total.ts": threeAbove }, "Three lines above");
  await shop.refresh();

  await expect(async () => {
    const [box, line, next] = await Promise.all([
      thread.boundingBox(),
      newLine(browser, 23).boundingBox(),
      newLine(browser, 24).boundingBox(),
    ]);
    expect(box!.y).toBeGreaterThanOrEqual(line!.y + line!.height);
    expect(box!.y + box!.height).toBeLessThanOrEqual(next!.y);
  }).toPass({ timeout: 10_000 });
});

test("a comment on a line the pull request also has is posted on the pull request's line", async ({
  shop,
  github,
  screen,
  browser,
}) => {
  const repo = await shop.open({ "total.ts": total }, { "total.ts": changed });
  repo.commit({ "total.ts": threeAbove }, "Three lines above");
  await shop.refresh();
  await expect(newLine(browser, 23)).toContainText("line 20 rounds to cents");

  await newLine(browser, 23, "number").click();
  await browser.keyboard.press("c");
  await screen.getByRole("textbox", { name: "Comment" }).fill("Use cents here");
  await screen.getByRole("button", { name: /Comment now/ }).click();

  await expect(screen.getByRole("heading", { name: "Comment posted" })).toBeVisible();
  const posted = github.threads.find((t) => t.body === "Use cents here");
  expect(posted).toMatchObject({ path: "total.ts", line: 20, side: "RIGHT" });
});
