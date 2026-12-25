import { expect, test } from "bun:test";
import type { CoReview } from "../platform/types";
import { coReviewNotesFor } from "./coReviewNotes";

test("a co-review's notes for a file sit on their lines, and on the file when the diff doesn't show the line", () => {
  const report = {
    covered: [
      { path: "a.ts", note: "Read the hook and its one caller." },
      { path: "b.ts", note: "Read." },
    ],
    cleared: [
      {
        path: "a.ts",
        line: 24,
        concern: "Fills again after a clear",
        why: "The ref remembers the value.",
        evidence: [],
      },
      { path: "a.ts", line: 90, concern: "Unused export", why: "Used by b.ts.", evidence: [] },
      { path: "a.ts", line: null, concern: "No test", why: "Covered by the form's test.", evidence: [] },
    ],
    structure: {
      said: "",
      notes: [
        { path: "a.ts", line: 26, note: "The effect does two jobs." },
        { path: null, line: null, note: "x" },
      ],
    },
  } as unknown as CoReview;
  const notes = coReviewNotesFor(report, "a.ts", (line) => line <= 33);
  expect(notes.map((n) => [n.line, n.kind, n.about])).toEqual([
    [0, "read", undefined],
    [24, "cleared", undefined],
    [0, "cleared", 90],
    [0, "cleared", undefined],
    [26, "structure", undefined],
  ]);
  expect(coReviewNotesFor(report, "c.ts", () => true)).toEqual([]);
  expect(coReviewNotesFor(null, "a.ts", () => true)).toEqual([]);
  // A report from before structure notes existed.
  expect(coReviewNotesFor({ ...report, structure: undefined } as unknown as CoReview, "b.ts", () => true)).toHaveLength(
    1,
  );
});
