import { expect, test } from "../test.ts";

/** Whether git is in the middle of a merge. */
const merging = (repo: { git(...args: string[]): string }) => {
  try {
    repo.git("rev-parse", "-q", "--verify", "MERGE_HEAD");
    return true;
  } catch {
    return false;
  }
};

/** `feat` and `main` both change `total.ts`'s one line, and `feat` merges `main`: git stops on it. */
function conflict(repo: { git(...args: string[]): string; commit(files: Record<string, string>): string }) {
  repo.git("checkout", "-q", "main");
  repo.commit({ "total.ts": "main's total\n" });
  repo.git("checkout", "-q", "feat");
  try {
    repo.git("merge", "-q", "main");
  } catch {
    // git exits non-zero when the merge stops on a conflict, which is the point.
  }
}

test("Abort the merge in the palette asks on its row, and only the second Enter aborts", async ({
  shop,
  screen,
  browser,
}) => {
  const repo = await shop.open({ "total.ts": "total\n" }, { "total.ts": "feat's total\n" });
  conflict(repo);
  await screen.getByRole("button", { name: "1 file in conflict. Resolve" }).click();
  await expect(screen.getByRole("complementary", { name: "Files in conflict" })).toBeVisible();

  await browser.keyboard.press("ControlOrMeta+k");
  await browser.keyboard.type("Abort the merge");
  await browser.keyboard.press("Enter");
  await expect(screen.getByRole("option", { name: "Abort the merge? Your picks are dropped." })).toBeVisible();
  expect(merging(repo)).toBe(true);

  await browser.keyboard.press("Enter");
  await expect(screen.getByRole("complementary", { name: "Files in conflict" })).toBeHidden();
  expect(merging(repo)).toBe(false);
});

test("Esc takes the palette's question back without aborting", async ({ shop, screen, browser }) => {
  const repo = await shop.open({ "total.ts": "total\n" }, { "total.ts": "feat's total\n" });
  conflict(repo);
  await screen.getByRole("button", { name: "1 file in conflict. Resolve" }).click();

  await browser.keyboard.press("ControlOrMeta+k");
  await browser.keyboard.type("Abort the merge");
  await browser.keyboard.press("Enter");
  await browser.keyboard.press("Escape");
  await expect(screen.getByRole("option", { name: "Abort the merge…" })).toBeVisible();
  await browser.keyboard.press("Escape");
  expect(merging(repo)).toBe(true);
});
