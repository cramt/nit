import { expect, test } from "../test.ts";

test("a pull request's review puts its owner's picture where nit's logo is", async ({ shop, browser }) => {
  await shop.open({ "total.ts": "a\n" }, { "total.ts": "b\n" });

  // The stand-in GitHub's pull request is github.com/acme/shop/pull/7. nit's icon shows until
  // the picture has loaded, so this checks the picture asked for, not the network.
  const owner = browser.locator('a[href="/"] img[data-owner]');
  await expect(owner).toHaveAttribute("src", "https://github.com/acme.png?size=64");
});
