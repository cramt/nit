import type { CoReview } from "../platform/types";

/**
 * What the last co-review said about a place in a file short of a comment: a concern it looked
 * into and let go, a note on how the change is built, or what it read the file for.
 */
export type CoReviewNote = {
  /** The line on the new side it sits under; 0 is the file, above its first change. */
  line: number;
  kind: "cleared" | "structure" | "read";
  text: string;
  /** For a cleared concern: why it was let go. */
  why?: string;
  /** The line it was about, when that line isn't in the diff and the note sits on the file. */
  about?: number;
};

/**
 * The co-review's notes for `path`, each on its line when the diff shows that line (`shown`) and
 * on the file when it doesn't: said about the code, they are read on the code, not only in the
 * report. Proposed comments are not here: they are drafts, already on their lines.
 */
export function coReviewNotesFor(
  report: CoReview | null,
  path: string,
  shown: (line: number) => boolean,
): CoReviewNote[] {
  if (!report) return [];
  const at = (line: number | null) => (line && shown(line) ? { line } : { line: 0, ...(line ? { about: line } : {}) });
  const notes: CoReviewNote[] = [];
  for (const c of report.covered) if (c.path === path && c.note) notes.push({ line: 0, kind: "read", text: c.note });
  for (const c of report.cleared)
    if (c.path === path) notes.push({ ...at(c.line), kind: "cleared", text: c.concern, why: c.why });
  // A report saved before nit read the change's structure has none.
  for (const n of report.structure?.notes ?? [])
    if (n.path === path) notes.push({ ...at(n.line), kind: "structure", text: n.note });
  return notes;
}
