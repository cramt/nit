import { beforeEach, expect, test } from "bun:test";
import type { ConflictFile, Conflicts } from "../../platform/types";

// The page's address, the window's width and its storage, which the modules read as they load.
Object.assign(globalThis, { location: { pathname: "/r/x/" }, matchMedia: () => ({ matches: false }) });
const { api } = await import("../../platform/api");
const { conflictFileQuery, conflictsQuery, queryClient } = await import("../../platform/query");
const { getState, setState } = await import("../../platform/state");
const session = await import("./session");
Reflect.deleteProperty(globalThis, "matchMedia");

const region = (n: number) => ({ base: `b${n}\n`, ours: `o${n}\n`, theirs: `t${n}\n`, lines: [1, 1, 1], rule: null });
const file = (path: string, n: number) =>
  ({
    path,
    seen: "s",
    kind: "both-modified",
    chunks: Array.from({ length: n }, (_, i) => [{ same: "x\n" }, region(i)]).flat(),
    last: [null, null],
  }) as unknown as ConflictFile;

const list = (resolved: string[] = []) =>
  ({
    operation: { kind: "merge" },
    files: [
      { path: "a.ts", regions: 2, resolved: resolved.includes("a.ts") },
      { path: "b.ts", regions: 3, resolved: resolved.includes("b.ts") },
    ],
  }) as unknown as Conflicts;

const written: unknown[] = [];
let finish = () => {};

beforeEach(() => {
  written.length = 0;
  queryClient.clear();
  queryClient.setQueryData(conflictsQuery.queryKey, list());
  for (const f of [file("a.ts", 2), file("b.ts", 3)]) queryClient.setQueryData(conflictFileQuery(f.path).queryKey, f);
  setState({ view: "review", conflict: { path: null, at: 0, picks: {}, undo: [] } });
  Object.assign(api, {
    conflicts: async () => list(["a.ts"]),
    resolveConflict: (w: unknown) => {
      written.push(w);
      return new Promise<void>((resolve) => {
        finish = resolve;
      });
    },
  });
  session.openConflicts();
});

const at = () => `${getState().conflict.path}:${getState().conflict.at}`;

test("the next conflict goes on into the next file, and back to the last of the one before", () => {
  session.moveConflict(1);
  session.moveConflict(1);
  expect(at()).toBe("b.ts:0");
  session.moveConflict(-1);
  expect(at()).toBe("a.ts:1");
});

test("undo goes to the conflict it was made on", () => {
  session.openConflicts("b.ts", 2);
  session.take("ours");
  session.openConflicts("a.ts");
  session.take("theirs");
  session.undo();
  expect(at()).toBe("a.ts:0");
  session.undo();
  expect(at()).toBe("b.ts:2");
  expect(getState().conflict.picks["b.ts"]).toEqual([null, null, null]);
});

test("a file with conflicts still open says how many, and goes to the first", async () => {
  session.openConflicts("b.ts", 1);
  session.take("ours");
  expect(session.markResolved()).rejects.toThrow("Pick a side for 2 conflicts first.");
  expect(at()).toBe("b.ts:0");
  expect(written).toEqual([]);
});

test("a file is written once however often it is asked, and takes no one back who left meanwhile", async () => {
  const pickAll = () => {
    session.openConflicts("a.ts", 0);
    session.take("ours");
    session.openConflicts("a.ts", 1);
    session.take("theirs");
  };
  pickAll();
  const first = session.markResolved();
  const second = session.markResolved();
  expect(written).toHaveLength(1);
  setState({ view: "review" });
  finish();
  await Promise.all([first, second]);
  expect(getState().view).toBe("review");
  // Still on it, it goes on to what is left.
  queryClient.setQueryData(conflictsQuery.queryKey, list());
  queryClient.setQueryData(conflictFileQuery("a.ts").queryKey, file("a.ts", 2));
  pickAll();
  queryClient.setQueryData(conflictsQuery.queryKey, list(["a.ts"]));
  const third = session.markResolved();
  finish();
  await third;
  expect(at()).toBe("b.ts:0");
});

test("past the last conflict of the last file it goes round to the first, and back", () => {
  session.openConflicts("b.ts", 2);
  session.moveConflict(1);
  expect(at()).toBe("a.ts:0");
  session.moveConflict(-1);
  expect(at()).toBe("b.ts:2");
  session.moveFile(1);
  expect(at()).toBe("a.ts:0");
  session.moveFile(-1);
  expect(at()).toBe("b.ts:0");
});

test("with one file, its conflicts go round; with one conflict in all, there is nowhere to move", () => {
  queryClient.setQueryData(conflictsQuery.queryKey, {
    operation: { kind: "merge" },
    files: [{ path: "a.ts", regions: 2, resolved: false }],
  } as unknown as Conflicts);
  session.openConflicts("a.ts", 1);
  expect(session.canMoveFile()).toBe(false);
  expect(session.canMoveConflict()).toBe(true);
  session.moveConflict(1);
  expect(at()).toBe("a.ts:0");
  session.moveConflict(-1);
  expect(at()).toBe("a.ts:1");
  queryClient.setQueryData(conflictFileQuery("a.ts").queryKey, file("a.ts", 1));
  expect(session.canMoveConflict()).toBe(false);
});

test("a whole file has no lines to keep both of, and marking it resolved says what to do instead", async () => {
  const whole = { path: "c.bin", seen: "s", kind: "deleted-by-them", chunks: null, last: [null, null] };
  queryClient.setQueryData(conflictFileQuery("c.bin").queryKey, whole as unknown as ConflictFile);
  session.openConflicts("c.bin");
  expect(session.canTakeBoth()).toBe(false);
  await expect(session.markResolved()).rejects.toThrow("keep a side's file, or delete it.");
  session.openConflicts("a.ts");
  expect(session.canTakeBoth()).toBe(true);
});

test("there is nothing to undo until a pick is made", () => {
  expect(session.canUndo()).toBe(false);
  session.take("ours");
  expect(session.canUndo()).toBe(true);
  session.undo();
  expect(session.canUndo()).toBe(false);
});

test("a file being written says so until the write is over", async () => {
  session.openConflicts("a.ts", 0);
  session.take("ours");
  session.openConflicts("a.ts", 1);
  session.take("theirs");
  const writing = session.markResolved();
  expect(session.isWriting("a.ts")).toBe(true);
  expect(session.isWriting("b.ts")).toBe(false);
  finish();
  await writing;
  expect(session.isWriting("a.ts")).toBe(false);
});

test("aborting the merge reads the list again at once", async () => {
  let aborted = 0;
  Object.assign(api, {
    abortMerge: async () => {
      aborted++;
    },
  });
  await session.abortMerge();
  expect(aborted).toBe(1);
  expect(queryClient.getQueryState(conflictsQuery.queryKey)?.isInvalidated).toBe(true);
});

test("marking a file resolved that is resolved already says so", async () => {
  queryClient.setQueryData(conflictsQuery.queryKey, list(["a.ts"]));
  queryClient.removeQueries({ queryKey: conflictFileQuery("a.ts").queryKey });
  session.openConflicts("a.ts");
  await expect(session.markResolved()).rejects.toThrow("This file is resolved already.");
});

test("what the merge view's keys can do changes, and is heard, when a conflict file is read", () => {
  queryClient.setQueryData(conflictsQuery.queryKey, {
    ...list(),
    files: [{ path: "a.ts", regions: 2, resolved: false }],
  } as unknown as Conflicts);
  queryClient.removeQueries({ queryKey: conflictFileQuery("a.ts").queryKey });
  // One file, not read yet: nothing to move to, no sides to keep both of.
  expect(session.conflictKeysNow()).toBe("falsefalsefalse");
  let heard = 0;
  const listening = session.onDidChangeConflictData(() => heard++);
  queryClient.setQueryData(conflictFileQuery("a.ts").queryKey, file("a.ts", 2));
  expect(heard).toBeGreaterThan(0);
  expect(session.conflictKeysNow()).toBe("falsetruetrue");
  listening.dispose();
  heard = 0;
  queryClient.setQueryData(conflictFileQuery("a.ts").queryKey, file("a.ts", 1));
  expect(heard).toBe(0);
});
