import { expect, test } from "../test.ts";

test("a review GitHub refuses says why in the box, keeps the summary, and Try again posts it", async ({
  shop,
  github,
  screen,
  browser,
}) => {
  await shop.open({ "total.ts": "total\n" }, { "total.ts": "total in cents\n" });
  github.refuseReview = "Resource not accessible by personal access token";
  await browser.keyboard.press("ControlOrMeta+Shift+Enter");
  const summary = screen.getByRole("textbox", { name: "Review summary" });
  await summary.fill("Reads well.");
  await screen.getByRole("button", { name: /^Submit review/ }).click();

  const said = screen.getByRole("alert").filter({ hasText: "Not posted." });
  await expect(said).toContainText("Resource not accessible by personal access token");
  await expect(said).toContainText("Your text is kept.");
  await expect(summary).toHaveValue("Reads well.");

  github.refuseReview = null;
  await screen.getByRole("button", { name: /^Try again/ }).click();
  await expect(said).toBeHidden();
});
