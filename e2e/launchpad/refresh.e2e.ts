import { expect, test } from "../test.ts";

test("Refresh reads the pull requests waiting for you again", async ({ shop, nit, github, app, screen }) => {
  const repo = shop.repo({ "a.ts": "a\n" }, { "a.ts": "b\n" });
  github.waiting.push({ number: 21, title: "Totals round to cents" });
  await shop.review(repo);
  await app.open(nit.url);
  // nit keeps what it read for 30 seconds, and a test before this one may have opened the Launchpad.
  await screen.getByRole("button", { name: /^Refresh/ }).click();
  await expect(screen.getByRole("button", { name: /Totals round to cents #21/ })).toBeVisible();

  github.waiting.push({ number: 22, title: "Taxes by region" });
  await screen.getByRole("button", { name: /^Refresh/ }).click();

  await expect(screen.getByRole("button", { name: /Taxes by region #22/ })).toBeVisible();
});

test("when GitHub doesn't answer, the Launchpad says so and keeps the last list", async ({
  shop,
  nit,
  github,
  app,
  screen,
}) => {
  const repo = shop.repo({ "a.ts": "a\n" }, { "a.ts": "b\n" });
  github.waiting.push({ number: 21, title: "Totals round to cents" });
  await shop.review(repo);
  await app.open(nit.url);
  // nit keeps what it read for 30 seconds, and a test before this one may have opened the Launchpad.
  await screen.getByRole("button", { name: /^Refresh/ }).click();
  await expect(screen.getByRole("button", { name: /Totals round to cents #21/ })).toBeVisible();

  github.down = true;
  await screen.getByRole("button", { name: /^Refresh/ }).click();

  await expect(screen.getByText("GitHub didn't answer")).toBeVisible();
  await expect(screen.getByRole("button", { name: /Totals round to cents #21/ })).toBeVisible();
});
