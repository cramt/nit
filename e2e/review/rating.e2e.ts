import { expect, lines, test } from "../test.ts";

// A two-line change to a function another file calls, beside a lock file made again: little to
// read, one place it can break.
const base = {
  "src/pay.ts": "export function chargeCard(amount: number) {\n  return amount;\n}\n",
  "src/checkout.ts": 'import { chargeCard } from "./pay";\n\nexport const total = chargeCard(5);\n',
};
const feat = {
  "src/pay.ts": "export function chargeCard(amount: number, currency: string) {\n  return amount;\n}\n",
  "pnpm-lock.yaml": lines(300, (n) => `lock ${n}`),
};

test("the review's level says why it's rated so, and a risk in it opens where it is", async ({ shop, screen }) => {
  await shop.open(base, feat);
  await screen.getByRole("button", { name: "Quick review, 2 risks" }).click();

  await expect(screen.getByText("2 lines to read in 1 file of 302 changed")).toBeVisible();
  // checkout.ts imports it and calls it.
  await screen.getByRole("menuitem", { name: /chargeCard changed shape; 2 places use it/ }).click();

  await expect(screen.getByRole("menu")).toBeHidden();
  await expect(screen.getByRole("navigation", { name: "File path" })).toContainText("chargeCard");
});

test("the file list marks the file whose change reaches other places", async ({ shop, screen }) => {
  await shop.open(base, feat);
  await expect(screen.getByRole("button", { name: "Quick review, 2 risks" })).toBeVisible();

  await expect(screen.getByRole("treeitem", { name: "pay.ts" })).toContainText("↗2");
});

test("the pull request panel shows what there is to read, and what was set aside", async ({ shop, screen }) => {
  await shop.open(base, feat);
  await screen.getByRole("button", { name: /^Pull request #7/ }).click();

  const card = screen.getByRole("region", { name: "Review effort" });
  await expect(card).toContainText("Quick");
  await expect(card).toContainText("Code to read");
  await expect(card).toContainText("Generated and lock files");
  await expect(card).toContainText("300");
});

test("the Launchpad shows a review's level and its first risk", async ({ shop, nit, app, screen, browser }) => {
  const repo = shop.repo(base, feat);
  await shop.review(repo);
  await expect(screen.getByRole("button", { name: /^Quick review/ })).toBeVisible();
  const review = new URL(await browser.url()).pathname;

  await app.open(nit.url);
  const row = browser.locator(`a[href$="${review}"]`);
  await expect(row).toContainText("Quick");
  await expect(row).toContainText("2 places");
});

test("a change nit finds no risk in says so, beside its green ring", async ({ shop, screen }) => {
  await shop.open({ "docs/pay.md": "Cards\n" }, { "docs/pay.md": "Cards and cash\n" });
  await screen.getByRole("button", { name: "Quick review, no risks found" }).click();

  await expect(screen.getByText("No risks found")).toBeVisible();
});

test("looking for hidden risks opens the AI panel on its co-review, which without AI says how to add it", async ({
  shop,
  screen,
}) => {
  await shop.open(base, feat);
  await screen.getByRole("button", { name: "Quick review, 2 risks" }).click();
  await screen.getByRole("menuitem", { name: "Look for hidden risks" }).click();

  await expect(screen.getByRole("dialog", { name: "AI" })).toContainText(
    "To run AI, add an Anthropic or OpenAI API key",
  );
});
