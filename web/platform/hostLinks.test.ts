import { expect, test } from "bun:test";
import { bookmarklet, changeLink, diffLink, fileLink, hostName, nitLink } from "./hostLinks";
import type { HostWeb } from "./types";

const on = (kind: HostWeb["kind"], host: string, more: Partial<HostWeb> = {}): HostWeb => ({
  url: `https://${host}/o/r`,
  kind,
  host,
  commit: "abc123",
  branch: "feat/x",
  pr: null,
  ...more,
});

test("a file's lines and the change's page are addressed as each host writes them, from the remote alone", () => {
  const lines = { start: 3, end: 9 };
  const gh = on("github", "github.com");
  expect(fileLink(gh, "src/a b.ts", lines)).toBe("https://github.com/o/r/blob/abc123/src/a%20b.ts#L3-L9");
  expect(fileLink(gh, "a.ts", { start: 3, end: 3 })).toBe("https://github.com/o/r/blob/abc123/a.ts#L3");
  expect(fileLink(gh, "a.ts")).toBe("https://github.com/o/r/blob/abc123/a.ts");
  expect(fileLink(on("gitlab", "gitlab.com"), "a.ts", lines)).toBe("https://gitlab.com/o/r/-/blob/abc123/a.ts#L3-9");
  expect(fileLink(on("bitbucket", "bitbucket.org"), "a.ts", lines)).toBe(
    "https://bitbucket.org/o/r/src/abc123/a.ts#lines-3:9",
  );
  expect(fileLink(on("gitea", "codeberg.org"), "a.ts", lines)).toBe(
    "https://codeberg.org/o/r/src/commit/abc123/a.ts#L3-L9",
  );
  // A branch never pushed has no commit there; a pull request's head, when known, is given.
  expect(fileLink(on("github", "github.com", { commit: null }), "a.ts")).toBeNull();
  expect(fileLink(on("github", "github.com", { commit: null }), "a.ts", undefined, "def")).toContain("/blob/def/");

  expect(changeLink(gh)).toBe("https://github.com/o/r/tree/feat/x");
  expect(changeLink(on("github", "github.com", { pr: 7 }))).toBe("https://github.com/o/r/pull/7");
  expect(changeLink(on("gitlab", "gitlab.com", { pr: 7 }))).toBe("https://gitlab.com/o/r/-/merge_requests/7");
  expect(changeLink(on("bitbucket", "bitbucket.org"))).toBe("https://bitbucket.org/o/r/branch/feat/x");
  expect(changeLink(on("github", "github.com", { branch: null }))).toBeNull();

  expect(hostName(gh)).toBe("GitHub");
  expect(hostName(on("gitlab", "gitlab.example.com"))).toBe("GitLab");
  // An unknown host is written as GitHub writes, and called by its own name.
  expect(hostName(on("github", "git.example.com"))).toBe("git.example.com");
});

// The anchors below are the hosts' own: read from github.com's and gitlab.com's pages for these paths.
test("lines of a pull request's diff are addressed as the host's diff page names them", async () => {
  const gh = on("github", "github.com", { pr: 2317 });
  const path = ".claude/rules/environment-configuration.md";
  const anchor = "diff-aea1d74b80cdac6a45f7501f25bddbc66f69d2a65a817ddee273ee589cff158d";
  expect(await diffLink(gh, path, "additions", { old: 75, new: 75 })).toBe(
    `https://github.com/o/r/pull/2317/files#${anchor}R75`,
  );
  expect(await diffLink(gh, path, "additions", { old: 75, new: 75 }, { old: 78, new: 80 })).toBe(
    `https://github.com/o/r/pull/2317/files#${anchor}R75-R80`,
  );
  // A removed line is on the left, by its old number.
  expect(await diffLink(gh, path, "deletions", { old: 76, new: 75 }, { old: 78, new: 75 })).toBe(
    `https://github.com/o/r/pull/2317/files#${anchor}L76-L78`,
  );
  // GitLab counts both sides, one line at a time.
  expect(
    await diffLink(on("gitlab", "gitlab.com", { pr: 7891 }), "magefiles/feature_flags.go", "additions", {
      old: 0,
      new: 14,
    }),
  ).toBe("https://gitlab.com/o/r/-/merge_requests/7891/diffs#bbb6ac555bec0798dcfbd1a66993a3d8f1805f53_0_14");
  // No pull request, or a host whose diff page nit can't address: the file's own link is given.
  expect(await diffLink(on("github", "github.com"), path, "additions", { old: 1, new: 1 })).toBeNull();
  expect(await diffLink(on("gitea", "codeberg.org", { pr: 3 }), path, "additions", { old: 1, new: 1 })).toBeNull();
});

test("nit's link to a pull request is its address on the forge after nit's scheme, whatever page of it", () => {
  expect(nitLink("https://github.com/acme/shop/pull/7", "nit")).toBe("nit://github.com/acme/shop/pull/7");
  expect(nitLink("https://git.acme.dev/team/app/pull/12/files#diff", "nit-dev")).toBe(
    "nit-dev://git.acme.dev/team/app/pull/12",
  );
  expect(nitLink("https://github.com/acme/shop/issues/7", "nit")).toBeNull();
  expect(nitLink("https://github.com/acme/shop/pull/7x", "nit")).toBeNull();
});

test("the bookmark opens the pull request on the page in nit, and says what it needs anywhere else", () => {
  const run = (host: string, pathname: string) => {
    const went: string[] = [];
    const said: string[] = [];
    const code = decodeURIComponent(bookmarklet("nit").slice("javascript:".length));
    new Function("location", "alert", code)({ host, pathname, assign: (to: string) => went.push(to) }, (m: string) =>
      said.push(m),
    );
    return { went, said };
  };
  expect(run("github.com", "/acme/shop/pull/7/files").went).toEqual(["nit://github.com/acme/shop/pull/7"]);
  const elsewhere = run("github.com", "/acme/shop/issues/7");
  expect(elsewhere.went).toEqual([]);
  expect(elsewhere.said).toEqual(["Open a pull request first: this opens it in nit."]);
});
