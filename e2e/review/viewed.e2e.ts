import type { Browser } from "@e2e-dev/web";
import type { Screen } from "e2e";
import { expect, lines, test } from "../test.ts";

/** What the file list hides is a setting every review shares: a test puts it back as it found it. */
async function hideInList(
  screen: Screen,
  browser: Browser,
  what: "Whitespace changes" | "Viewed files",
  hide: boolean,
) {
  await screen.getByRole("button", { name: /^Hide files/ }).click();
  const item = screen.getByRole("menuitemcheckbox", { name: new RegExp(`^${what}`) });
  if ((await item.getAttribute("aria-checked")) !== String(hide)) await item.click();
  await browser.keyboard.press("Escape");
}

// total.ts changes on line 1; line 30 is far enough away that no hunk shows it.
const base = { "total.ts": lines(40), "notes.md": "notes\n" };
const feat = { "total.ts": lines(40, (n) => (n === 1 ? "line 1 rounds" : `line ${n}`)), "notes.md": "notes\nmore\n" };

test("with whitespace hidden, a viewed file stays viewed after a commit that only changes its whitespace", async ({
  shop,
  screen,
  browser,
}) => {
  const repo = await shop.open(base, feat);
  await hideInList(screen, browser, "Whitespace changes", true);
  await screen.getByRole("treeitem", { name: "total.ts" }).click();
  await screen.getByRole("button", { name: "Viewed", exact: true }).click();
  await expect(screen.getByText("1 of 2 viewed")).toBeVisible();

  repo.commit(
    { "total.ts": lines(40, (n) => (n === 1 ? "line 1 rounds" : n === 30 ? "    line 30" : `line ${n}`)) },
    "Indent",
  );
  repo.commit({ "notes.md": "notes\nmore\nand more\n" }, "Touch another file");
  await shop.refresh();

  await expect(screen.getByText("1 of 2 viewed")).toBeVisible();
  await expect(screen.getByText("0 of 2 viewed")).toBeHidden();
  await hideInList(screen, browser, "Whitespace changes", false);
});

test("a viewed file is no longer viewed once what it shows changes", async ({ shop, screen }) => {
  const repo = await shop.open(base, feat);
  await screen.getByRole("treeitem", { name: "total.ts" }).click();
  await screen.getByRole("button", { name: "Viewed", exact: true }).click();
  await expect(screen.getByText("1 of 2 viewed")).toBeVisible();

  repo.commit({ "total.ts": lines(40, (n) => (n === 1 ? "line 1 rounds to cents" : `line ${n}`)) }, "Cents");
  await shop.refresh();

  await expect(screen.getByText("0 of 2 viewed")).toBeVisible();
});

test("with viewed files hidden, k goes back to the file you just marked viewed", async ({ shop, screen, browser }) => {
  await shop.open({ "a.ts": "a\n", "b.ts": "b\n" }, { "a.ts": "a2\n", "b.ts": "b2\n" });
  await hideInList(screen, browser, "Viewed files", true);
  const path = screen.getByRole("navigation", { name: "File path" });
  await screen.getByRole("treeitem", { name: "a.ts" }).click();
  await screen.getByRole("button", { name: "Viewed", exact: true }).click();
  await expect(path).toContainText("b.ts");
  await expect(screen.getByRole("treeitem", { name: "a.ts" })).toBeHidden();

  await browser.keyboard.press("k");

  await expect(path).toContainText("a.ts");
  await expect(screen.getByRole("button", { name: "Viewed", exact: true })).toHaveAttribute("aria-pressed", "true");
  await hideInList(screen, browser, "Viewed files", false);
});
