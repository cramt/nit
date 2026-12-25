import { expect, test } from "bun:test";
import type { IntelStatus } from "./api";
import { afterChange, afterLoad, afterSeeing, changeText, liveGitHub, newComments, untilReady } from "./live";
import type { GitHubState, Thread } from "./types";

const comment = (id: string, author = "ana") => ({ id, author, avatar: null, body: "", createdAt: "", url: "" });
const thread = (id: string, ids: [string, string?][]): Thread => ({
  id,
  path: "a.ts",
  side: "additions",
  line: 1,
  startLine: null,
  subject: "line",
  resolved: false,
  outdated: false,
  comments: ids.map(([c, a]) => comment(c, a)),
});
const ready = (threads: Thread[]) => ({ status: "ready", viewer: "me", threads }) as unknown as GitHubState;

test("a reply and a new thread from someone else are new; yours and what was there aren't", () => {
  const before = ready([thread("t1", [["c1"]])]);
  const after = ready([thread("t1", [["c1"], ["c2"], ["c3", "me"]]), thread("t2", [["c4"]])]);
  expect(newComments(before, after)).toEqual(["c2", "c4"]);
});

test("nothing is new against the first answer or an unavailable one", () => {
  const after = ready([thread("t1", [["c1"]])]);
  expect(newComments(null, after)).toEqual([]);
  expect(newComments({ status: "unavailable", reason: "x" }, after)).toEqual([]);
});

test("the out-of-date bar names what moved", () => {
  const c = { commits: 0, forcePushed: false, baseMoved: false, files: false, seen: 1 };
  expect(changeText({ ...c, commits: 1, baseMoved: true })).toBe("1 new commit · base moved");
  expect(changeText({ ...c, commits: 3 })).toBe("3 new commits");
  expect(changeText({ ...c, commits: 2, forcePushed: true })).toBe("rewritten");
  expect(changeText({ ...c, files: true })).toBe("files edited");
});

test("a comment pushed between two states is new until its thread is looked at, and nothing else changes", () => {
  const s = { github: ready([thread("t1", [["c1"]])]), freshComments: new Set<string>() };
  const change = liveGitHub(s, ready([thread("t1", [["c1"], ["c2"]])]));
  // Only the pull request and the new marks: a draft being written is never part of it.
  expect(Object.keys(change).sort()).toEqual(["freshComments", "github"]);
  expect([...(change.freshComments ?? [])]).toEqual(["c2"]);
  const seen = afterSeeing({ github: change.github, freshComments: change.freshComments ?? new Set() }, "t1");
  expect(seen?.size).toBe(0);
  expect(afterSeeing({ github: change.github, freshComments: new Set() }, "t1")).toBeNull();
});

test("the re-ask waits while the server loads and goes once it is ready", async () => {
  const states = ["starting", "loading", "ready"];
  const status = async () =>
    ({
      providers: [{ id: "go", source: "lsp", state: states.shift() ?? "ready" }],
      file: { path: "main.go", provider: "go" },
    }) as unknown as IntelStatus;
  expect(await untilReady("main.go", status, () => true, 1)).toBe(true);
  expect(states).toEqual([]);
  // A closed peek, or no server for the file: no question.
  expect(await untilReady("main.go", status, () => false, 1)).toBe(false);
  const none = async () => ({ providers: [], file: { path: "x", provider: "tree-sitter" } }) as unknown as IntelStatus;
  expect(await untilReady("x", none, () => true, 1)).toBe(false);
});

test("a change the review on screen already includes isn't news, and one found after it is", () => {
  const edited = (seen: number) => ({ commits: 0, forcePushed: false, baseMoved: false, files: true, seen });
  expect(afterChange(null, edited(5), 5)).toBeNull();
  expect(afterChange(null, edited(6), 5)).toEqual(edited(6));
  // A review of another branch than the one checked out includes nothing it can count.
  expect(afterChange(null, edited(5), null)).toEqual(edited(5));
});

test("a load clears what it includes, and leaves what came after it, or is only on GitHub", () => {
  const edited = (seen: number | null) => ({ commits: 0, forcePushed: false, baseMoved: true, files: false, seen });
  const known = edited(9);
  expect(afterLoad(known, known, 3)).toBeNull(); // known before the load was asked for
  expect(afterLoad(edited(3), null, 3)).toBeNull();
  expect(afterLoad(edited(4), null, 3)).toEqual(edited(4));
  expect(afterLoad(edited(null), null, 3)).toEqual(edited(null));
  expect(afterLoad(known, known, null)).toBe(known); // another branch is checked out
});

test("a push to the pull request stays said when a file is edited after it", () => {
  const pushed = { commits: 2, forcePushed: false, baseMoved: false, files: false, seen: null };
  const edited = { commits: 0, forcePushed: false, baseMoved: false, files: true, seen: 7 };
  expect(afterChange(pushed, edited, 3)).toEqual({ ...pushed, files: true });
});
