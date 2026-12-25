import { expect, test } from "../test.ts";

test("a folder you closed stays closed when a commit adds a file to it", async ({ shop, screen }) => {
  const repo = await shop.open(
    { "src/money/total.ts": "a\n", "README.md": "hi\n" },
    { "src/money/total.ts": "a\nb\n", "src/money/tax.ts": "c\n", "README.md": "hi there\n" },
  );
  const folder = screen.getByRole("treeitem", { name: "src / money" });
  await folder.click();
  await expect(folder).toHaveAttribute("aria-expanded", "false");

  repo.commit({ "src/money/fees.ts": "d\n" }, "Fees");
  await shop.refresh();

  await expect(screen.getByText("0 of 4 viewed")).toBeVisible();
  await expect(folder).toHaveAttribute("aria-expanded", "false");
  await expect(screen.getByRole("treeitem", { name: "fees.ts" })).toBeHidden();
});

test("a file clicked while the list is still scrolling opens", async ({ shop, browser, screen }) => {
  const many = Object.fromEntries(
    Array.from({ length: 80 }, (_, i) => [`file-${String(i).padStart(2, "0")}.ts`, "a\n"]),
  );
  await shop.open({ "read.me": "a\n" }, many);
  const list = (await screen.getByRole("treeitem", { name: "file-05.ts" }).boundingBox())!;

  await browser.mouse.move(list.x + 40, list.y + list.height / 2);
  await browser.mouse.wheel(0, 400);
  // The list has moved and come to rest, and still counts as scrolling for a moment.
  const scrolling = await browser.evaluate(async () => {
    const tree = [...document.querySelectorAll("*")].find((e) =>
      e.shadowRoot?.querySelector("[data-file-tree-virtualized-scroll]"),
    )!.shadowRoot!;
    const list = tree.querySelector("[data-file-tree-virtualized-scroll]")!;
    let before = 0;
    while (list.scrollTop === 0 || list.scrollTop !== before) {
      before = list.scrollTop;
      await new Promise(requestAnimationFrame);
    }
    return !!tree.querySelector("[data-is-scrolling]");
  });
  expect(scrolling).toBe(true);
  await browser.mouse.down();
  await browser.mouse.up();

  // The row that scrolled under the pointer is the file on screen.
  const path = screen.getByRole("navigation", { name: "File path" });
  await expect(path).not.toHaveText("file-00.ts");
  await expect(path).not.toHaveText("file-05.ts");
});
