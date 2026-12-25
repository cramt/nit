import { expect, test } from "bun:test";
import { type FileDiffMetadata, parsePatchFiles } from "@pierre/diffs";
import {
  changeAt,
  diffLineAt,
  firstInRange,
  inTreeOrder,
  revertAt,
  rows,
  rowsBetween,
  rowText,
  textOfLines,
} from "./lines";

test("rows walk context, deletions then additions with the right line numbers", () => {
  const file = {
    hunks: [
      {
        deletionStart: 1,
        additionStart: 1,
        hunkContent: [
          { type: "context", lines: 2 },
          { type: "change", deletions: 1, additions: 2 },
          { type: "context", lines: 1 },
        ],
      },
    ],
  } as unknown as FileDiffMetadata;
  const got = rows(file).map((r) => `${r.side[0]}${r.line}${r.changeStart ? "*" : ""}`);
  expect(got).toEqual(["a1", "a2", "d3*", "a3", "a4", "a5"]);
});

test("full rows fill the unchanged lines around hunks", () => {
  const file = {
    isPartial: false,
    additionLines: Array.from({ length: 8 }, (_, i) => `l${i + 1}`),
    hunks: [{ deletionStart: 3, additionStart: 3, hunkContent: [{ type: "change", deletions: 1, additions: 1 }] }],
  } as unknown as FileDiffMetadata;
  const got = rows(file, true).map((r) => `${r.side[0]}${r.line}`);
  expect(got).toEqual(["a1", "a2", "d3", "a3", "a4", "a5", "a6", "a7", "a8"]);
  expect(rows(file).map((r) => `${r.side[0]}${r.line}`)).toEqual(["d3", "a3"]);
});

test("a changed symbol jumps to its edit inside the span", () => {
  const edits = [5329, 25501, 25513, 25525, 31411];
  expect(firstInRange(edits, 25333, 30000)).toBe(25501);
  expect(firstInRange(edits, 30122, 34000)).toBe(31411);
  expect(firstInRange(edits, 25502, 25512)).toBeUndefined();
});

test("inTreeOrder puts folders first at each level, keeping folders together", () => {
  const paths = [
    "b.ts",
    "src/z.ts",
    "a.md",
    "src/lib/x.ts",
    "src/a.ts",
    "docs/readme.md",
    "src/lib/a10.ts",
    "src/lib/a2.ts",
  ];
  expect(names(inTreeOrder(paths.map((name) => ({ name }))))).toEqual([
    "docs/readme.md",
    "src/lib/a2.ts",
    "src/lib/a10.ts",
    "src/lib/x.ts",
    "src/a.ts",
    "src/z.ts",
    "a.md",
    "b.ts",
  ]);
});

test("inTreeOrder handles the names that crashed the tree", () => {
  // "Builder input must be sorted before appendPaths()": localeCompare put floor-data.ts first.
  const paths = [
    "apps/cell/src/Floor3D.tsx",
    "apps/cell/src/floor-data.ts",
    "apps/cell/src/Floor.tsx",
    "a10.ts",
    "a2.ts",
  ];
  expect(names(inTreeOrder(paths.map((name) => ({ name }))))).toEqual([
    "apps/cell/src/Floor3D.tsx",
    "apps/cell/src/floor-data.ts",
    "apps/cell/src/Floor.tsx",
    "a2.ts",
    "a10.ts",
  ]);
});

const names = (files: { name: string }[]) => files.map((f) => f.name);

test("inTreeOrder keeps one entry for a path given twice, so the tree never throws on it", () => {
  const files = [
    { name: "notes.md", kind: "deleted" },
    { name: "keep.md", kind: "changed" },
    { name: "notes.md", kind: "new" },
  ];
  expect(inTreeOrder(files)).toEqual([
    { name: "keep.md", kind: "changed" },
    { name: "notes.md", kind: "deleted" },
  ]);
});

test("revertAt gives each change's base lines back between its context, from the new side", () => {
  const patch = [
    "diff --git a/f.ts b/f.ts",
    "--- a/f.ts",
    "+++ b/f.ts",
    "@@ -1,8 +1,8 @@",
    " a",
    " b",
    "-old",
    "+new",
    " c",
    " d",
    "-gone",
    " e",
    " f",
    "+added",
    "",
  ].join("\n");
  const file = parsePatchFiles(patch)[0].files[0];
  expect(revertAt(file, { side: "additions", line: 3 })).toEqual({
    start: 1,
    expect: ["a", "b", "new", "c", "d"],
    put: ["a", "b", "old", "c", "d"],
  });
  // Removed only: reached on its red line, it comes back between its context.
  expect(revertAt(file, { side: "deletions", line: 6 })).toEqual({
    start: 4,
    expect: ["c", "d", "e", "f"],
    put: ["c", "d", "gone", "e", "f"],
  });
  // Added only, at the end: it goes.
  expect(revertAt(file, { side: "additions", line: 8 })).toEqual({
    start: 6,
    expect: ["e", "f", "added"],
    put: ["e", "f"],
  });
  expect(revertAt(file, { side: "additions", line: 1 })).toBeNull();
});

// GitLab's own counts for these lines, read from a merge request's diff: five lines removed at
// old 357-361 where the new side stands at 357, then one added, new 357, where the old stands at 362.
test("a line of the diff is counted as a host's diff page counts it, and one outside the hunks isn't one", () => {
  const file = {
    isPartial: true,
    hunks: [
      {
        deletionStart: 355,
        additionStart: 355,
        hunkContent: [
          { type: "context", lines: 2 },
          { type: "change", deletions: 5, additions: 1 },
          { type: "context", lines: 1 },
        ],
      },
    ],
  } as unknown as FileDiffMetadata;
  expect(diffLineAt(file, { side: "additions", line: 356 })).toEqual({ old: 356, new: 356 });
  expect(diffLineAt(file, { side: "deletions", line: 357 })).toEqual({ old: 357, new: 357 });
  expect(diffLineAt(file, { side: "deletions", line: 361 })).toEqual({ old: 361, new: 357 });
  expect(diffLineAt(file, { side: "additions", line: 357 })).toEqual({ old: 362, new: 357 });
  // The context after: the new side is four lines behind the old.
  expect(diffLineAt(file, { side: "additions", line: 358 })).toEqual({ old: 362, new: 358 });
  expect(diffLineAt(file, { side: "deletions", line: 362 })).toEqual({ old: 362, new: 358 });
  // Lines the whole file shows, not the diff.
  expect(diffLineAt(file, { side: "additions", line: 10 })).toBeNull();
  expect(diffLineAt(file, { side: "additions", line: 359 })).toBeNull();
});

test("a selection copies the rows between its ends as the view shows them, with each row's text", () => {
  const patch = [
    "diff --git a/f.ts b/f.ts",
    "--- a/f.ts",
    "+++ b/f.ts",
    "@@ -1,4 +1,4 @@",
    " a",
    "-old",
    "+new",
    " c",
    " d",
    "",
  ].join("\n");
  const file = parsePatchFiles(patch)[0].files[0];
  const text = (
    column: "old" | "new" | "both",
    from: number,
    to: number,
    side: "additions" | "deletions" = "additions",
  ) =>
    rowsBetween(file, false, { side, line: from }, { side: "additions", line: to }, column)
      ?.map((r) => rowText(file, r))
      .join("|");
  // The unified view shows the removed line between: it is copied too, from either end.
  expect(text("both", 1, 4)).toBe("a|old|new|c|d");
  expect(text("both", 4, 1)).toBe("a|old|new|c|d");
  // The split view's new column has no removed line, and its old column no added one.
  expect(text("new", 1, 4)).toBe("a|new|c|d");
  // A selection begun on an unchanged line in the old column starts there.
  expect(text("old", 1, 3, "deletions")).toBe("a|old|c");
  expect(rowsBetween(file, false, { side: "additions", line: 99 }, { side: "additions", line: 1 }, "both")).toBeNull();
  // One side's lines, for Copy lines: all from the diff, or null when some are folded away.
  expect(textOfLines(file, "additions", 1, 3)).toBe("a\nnew\nc");
  expect(textOfLines(file, "deletions", 2, 2)).toBe("old");
  expect(textOfLines(file, "additions", 3, 99)).toBeNull();
});

test("the change a point is in counts from the top, and a point above the first is in none", () => {
  const file = {
    hunks: [
      {
        deletionStart: 1,
        additionStart: 1,
        hunkContent: [
          { type: "context", lines: 1 },
          { type: "change", deletions: 1, additions: 1 },
          { type: "context", lines: 2 },
          { type: "change", deletions: 0, additions: 2 },
        ],
      },
    ],
  } as unknown as FileDiffMetadata;
  const r = rows(file);
  expect(changeAt(r, { side: "additions", line: 1 })).toEqual({ at: 0, of: 2 });
  expect(changeAt(r, { side: "additions", line: 2 })).toEqual({ at: 1, of: 2 });
  expect(changeAt(r, { side: "additions", line: 3 })).toEqual({ at: 1, of: 2 });
  expect(changeAt(r, { side: "additions", line: 6 })).toEqual({ at: 2, of: 2 });
  expect(changeAt(r, null)).toEqual({ at: 0, of: 2 });
});
