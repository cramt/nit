import type { Browser } from "@e2e-dev/web";
import type { Repo } from "../nit.ts";
import { expect, type Shop, test } from "../test.ts";

/** `feat`, whose one line origin's main has since changed its own way: merging it in would conflict. */
function behindMain(shop: Shop): Repo {
  const repo = shop.repo({ "total.ts": "total\n" }, { "total.ts": "feat's total\n" });
  repo.git("checkout", "-q", "main");
  repo.commit({ "total.ts": "main's total\n" });
  repo.git("update-ref", "refs/remotes/origin/main", "HEAD");
  repo.git("checkout", "-q", "feat");
  return repo;
}

/** What the server says merging would conflict on, so a missing warning isn't just a late one. */
const conflicts = (browser: Browser) =>
  browser.evaluate(async () => {
    const answer = await fetch(`${location.pathname}api/merge`);
    return (await answer.json()).conflicts?.length;
  });

/** The mark on the file's row in the tree. */
const marked = '[title^="Would conflict with main"]';
const warning = { name: "Merging main: 1 file would conflict" };

test("An open pull request warns of the files main would conflict with", async ({ shop, screen, browser }) => {
  await shop.review(behindMain(shop));
  await expect(screen.getByRole("button", warning)).toBeVisible();
  await expect(browser.locator(marked)).toBeVisible();
});

test("A merged pull request says so, and doesn't warn about merging main into it", async ({
  shop,
  github,
  screen,
  browser,
}) => {
  const repo = behindMain(shop);
  github.prState = "MERGED";
  await shop.review(repo);
  await expect(screen.getByRole("button", { name: "Pull request #7, merged" })).toBeVisible();
  expect(await conflicts(browser)).toBe(1);
  await expect(screen.getByRole("button", warning)).toBeHidden();
  // The file's row is drawn again, now that the conflict is known.
  await browser.keyboard.press("v");
  await expect(browser.locator('[title^="Viewed"]')).toBeVisible();
  await browser.keyboard.press("v");
  await expect(browser.locator('[title^="Viewed"]')).toBeHidden();
  await expect(browser.locator(marked)).toBeHidden();
});

test("New commits on a merged branch are new work, which main can conflict with", async ({ shop, github, screen }) => {
  const repo = behindMain(shop);
  github.prState = "MERGED";
  repo.commit({ "more.ts": "more\n" });
  await shop.review(repo);
  await expect(screen.getByRole("button", warning)).toBeVisible();
  await expect(screen.getByRole("button", { name: "Pull request #7, merged" })).toBeHidden();
});
