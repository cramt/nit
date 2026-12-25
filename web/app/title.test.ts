import { expect, test } from "bun:test";
import { tabTitle } from "./title";

test("a tab is titled by its pull request, or by its branch and base", () => {
  const data = { repo: "/Users/me/code/shop-fix-tax", branch: "fix/tax", base: "origin/main" };
  expect(tabTitle(null, null)).toBe("nit");
  expect(tabTitle(data, null)).toBe("fix/tax → origin/main · shop-fix-tax");
  expect(tabTitle({ ...data, base: "HEAD" }, null)).toBe("fix/tax → uncommitted changes · shop-fix-tax");
  const pr = { number: 2139, title: "Send part files", url: "https://github.com/acme/shop/pull/2139" };
  expect(tabTitle(data, pr)).toBe("#2139 Send part files · shop");
});
