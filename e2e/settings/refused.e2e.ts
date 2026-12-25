import { chmodSync } from "node:fs";
import { expect, test } from "../test.ts";

test("a setting nit can't save says so on its row, and Try again saves it once it can", async ({
  shop,
  nit,
  app,
  screen,
}) => {
  await shop.open({ "a.ts": "a\n" }, { "a.ts": "b\n" });
  await app.open(`${nit.url}/settings?page=diff`);
  const wrap = screen.getByRole("switch", { name: "Wrap long lines" });
  const before = await wrap.getAttribute("aria-checked");
  const flipped = before === "true" ? "Off" : "On";
  chmodSync(nit.configDir, 0o555);
  try {
    await wrap.click();
    await expect(screen.getByRole("alert").filter({ hasText: `${flipped} wasn't saved:` })).toBeVisible();
    await expect(wrap).toHaveAttribute("aria-checked", String(before));
  } finally {
    chmodSync(nit.configDir, 0o755);
  }
  await screen.getByRole("button", { name: "Try again" }).click();
  await expect(screen.getByRole("alert").filter({ hasText: "wasn't saved" })).toBeHidden();
  await expect(wrap).toHaveAttribute("aria-checked", String(before !== "true"));
  // Put back as it was: the nit is shared by the worker's tests.
  await wrap.click();
  await expect(wrap).toHaveAttribute("aria-checked", String(before));
});
