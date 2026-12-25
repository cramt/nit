import { expect, test } from "../test.ts";

test("About shows what each release brought, this nit's first", async ({ shop, nit, app, screen }) => {
  await shop.open({ "a.ts": "a\n" }, { "a.ts": "b\n" });
  await app.open(`${nit.url}/settings?page=about`);
  const version = await screen
    .getByText(/^\d+\.\d+\.\d+$/)
    .first()
    .textContent();

  await screen.getByRole("button", { name: "What's new" }).click();

  const sheet = screen.getByRole("dialog", { name: "What's new in nit" });
  await expect(sheet).toBeVisible();
  await expect(sheet.getByRole("heading", { level: 3 }).first()).toHaveText(`nit ${version}`);
});
