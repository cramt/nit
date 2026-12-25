import type { Browser } from "@e2e-dev/web";
import { expect, test } from "../test.ts";

type Update =
  | { state: "running"; stage: string; done: number; total: number; since: number }
  | { state: "failed"; reason: string }
  | null;

/** A nit that found 99.0.0, and does with the update what the test says. */
async function offerUpdate(browser: Browser) {
  const server = { update: null as Update, asked: 0, take: () => {} };
  await browser.route(/\/api\/about(\?.*)?$/, async (route) => {
    server.asked++;
    const about = JSON.parse(await (await route.fetch()).text());
    await route.fulfill({ json: { ...about, latest: "99.0.0", install: "binary", update: server.update } });
  });
  await browser.route({ method: "POST", url: "**/api/update" }, async (route) => {
    await new Promise<void>((done) => {
      server.take = done;
    });
    await route.fulfill({ json: { started: true } });
  });
  return server;
}

test("a newer nit is offered in the page's bar, over nothing, and one press of Update is enough", async ({
  shop,
  nit,
  app,
  browser,
  screen,
}) => {
  await shop.review(shop.repo({ "a.ts": "a\n" }, { "a.ts": "b\n" }));
  const server = await offerUpdate(browser);
  await app.open(nit.url);

  const badge = screen.getByRole("button", { name: "Update", exact: true });
  await expect(badge).toBeVisible();
  await expect(screen.getByText("nit 99.0.0 is out")).toBeHidden();
  await badge.click();
  await expect(screen.getByRole("dialog", { name: "nit 99.0.0 is out" })).toBeVisible();

  await screen.getByRole("button", { name: "Update and restart" }).click();
  const updating = screen.getByRole("dialog", { name: "Updating to nit 99.0.0…" });
  await expect(updating).toBeVisible();
  // The server hasn't taken it yet, and says so each time the page asks.
  const before = server.asked;
  await expect.poll(() => server.asked, { timeout: 10_000 }).toBeGreaterThan(before + 1);
  await expect(updating).toBeVisible();

  server.update = { state: "running", stage: "download", done: 4 << 20, total: 18 << 20, since: Date.now() };
  server.take();
  await expect(screen.getByRole("dialog", { name: "Downloading 4 of 18 MB" })).toBeVisible();
});

test("with the file list closed, the update is offered beside the file's name", async ({ shop, browser, screen }) => {
  await offerUpdate(browser);
  await shop.review(shop.repo({ "a.ts": "a\n" }, { "a.ts": "b\n" }));
  await expect(screen.getByRole("button", { name: "Update", exact: true })).toBeVisible();

  // The list's foot has room for it.
  const foot = await browser.evaluate(() => {
    const footer = document.querySelector("aside footer");
    return footer ? footer.scrollWidth - footer.clientWidth : -1;
  });
  expect(foot).toBe(0);

  await screen.getByRole("button", { name: /^Hide file list/ }).click();

  await screen.getByRole("button", { name: "Update", exact: true }).click();
  await expect(screen.getByRole("button", { name: "Update and restart" })).toBeVisible();
});

test("Settings says how an update it started goes, and why it failed", async ({ shop, nit, app, browser, screen }) => {
  await shop.review(shop.repo({ "a.ts": "a\n" }, { "a.ts": "b\n" }));
  const server = await offerUpdate(browser);
  await app.open(`${nit.url}/settings?page=about`);

  await screen.getByRole("button", { name: "Update to 99.0.0" }).click();
  await expect(screen.getByText("Updating to nit 99.0.0…")).toBeVisible();
  server.update = { state: "failed", reason: "No connection to GitHub." };
  // Said before the server took the update, and again after in the same words: only then is it news.
  const before = server.asked;
  await expect.poll(() => server.asked, { timeout: 10_000 }).toBeGreaterThan(before + 1);
  server.take();

  await expect(screen.getByRole("alert")).toHaveText(/^No connection to GitHub\./, { timeout: 10_000 });
  await expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
});
