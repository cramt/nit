import { type Browser, test as base } from "@e2e-dev/web";
import { expect } from "e2e";
import { type FakeGitHub, startGitHub } from "./github.ts";
import { makeRepo, type Nit, type Repo, startNit } from "./nit.ts";

export { expect };

/** `count` numbered lines of text, "line 1" to "line N" unless `line` says otherwise. */
export function lines(count: number, line = (n: number) => `line ${n}`) {
  return `${Array.from({ length: count }, (_, i) => line(i + 1)).join("\n")}\n`;
}

/** Line `n` on the diff's new side: its code, or its number in the gutter. */
export function newLine(browser: Browser, n: number, part: "code" | "number" = "code") {
  const cell = part === "code" ? `[data-line="${n}"]` : `[data-column-number="${n}"]`;
  return browser.locator(`[data-additions] ${cell}`);
}

export interface Shop {
  /**
   * A repository (`main` with `base`, `feat` on top with `feat`, checked out) whose branch is
   * GitHub's pull request #7, at the commit `feat` is on now.
   */
  repo(base: Record<string, string>, feat: Record<string, string>): Repo;
  /** Opens the review of `repo` against main, signed in, once the page has read it. */
  review(repo: Repo): Promise<void>;
  /** `repo` and `review` in one. */
  open(base: Record<string, string>, feat: Record<string, string>): Promise<Repo>;
  /** Brings the review up to the code after a commit, with the button the page offers. */
  refresh(): Promise<void>;
}

/** e2e's `test`, with a nit and a GitHub for each worker and a repository for each test. */
export const test = base.extend<{ shop: Shop }, { github: FakeGitHub; nit: Nit }>({
  github: [
    // biome-ignore lint/correctness/noEmptyPattern: e2e reads a fixture's needs from its first parameter, and this one has none
    async ({}, use) => {
      const github = await startGitHub();
      await use(github);
      await github.close();
    },
    { scope: "worker" },
  ],
  nit: [
    async ({ github }, use) => {
      const nit = await startNit(github.url);
      await use(nit);
      nit.stop();
    },
    { scope: "worker" },
  ],
  shop: async ({ nit, github, app, screen }, use) => {
    const made: Repo[] = [];
    const shop: Shop = {
      repo(baseFiles, featFiles) {
        const repo = makeRepo(baseFiles, featFiles);
        made.push(repo);
        github.reset(repo.git("rev-parse", "HEAD"), repo.git("rev-parse", "main"));
        return repo;
      },
      async review(repo) {
        await app.open(nit.review(repo));
        await expect(screen.getByRole("navigation", { name: "File path" })).toBeVisible();
      },
      async open(baseFiles, featFiles) {
        const repo = shop.repo(baseFiles, featFiles);
        await shop.review(repo);
        return repo;
      },
      async refresh() {
        const refresh = screen.getByRole("button", { name: "Refresh R" });
        await refresh.click();
        await expect(refresh).toBeHidden();
      },
    };
    await use(shop);
    for (const repo of made) repo.remove();
  },
});
