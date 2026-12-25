import { expect, lines, test } from "../test.ts";

/** As coming back to the tab: the page reads the review again. */
const comeBack = () => document.dispatchEvent(new Event("visibilitychange"));

test("main merged in: coming back shows the branch's own change, not main's files, and nothing is out of date", async ({
  shop,
  browser,
  screen,
}) => {
  const repo = await shop.open({ "total.ts": lines(5) }, { "total.ts": lines(5, (n) => `line ${n} changed`) });
  // Main moves on by two files, and is merged into the branch being reviewed.
  repo.git("checkout", "-q", "main");
  repo.commit({ "from-main.ts": lines(3), "also-from-main.ts": lines(3) }, "Main moves on");
  repo.git("checkout", "-q", "feat");
  repo.git("merge", "-q", "--no-edit", "main");
  repo.write({ "mine.ts": lines(2) });

  const outOfDate = screen.getByRole("button", { name: "Refresh R" });
  await expect(outOfDate).toBeVisible();
  await browser.evaluate(comeBack);

  await expect(screen.getByRole("treeitem", { name: "mine.ts" })).toBeVisible();
  await expect(outOfDate).toBeHidden();
  await expect(screen.getByRole("treeitem", { name: "from-main.ts" })).toHaveCount(0);
});
