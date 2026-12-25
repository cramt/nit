import type { CoReview, Draft } from "../platform/types";

const at = (path: string | null, line?: number | null) => (path ? `\`${path}${line ? `:${line}` : ""}\`` : "");

/**
 * The whole co-review as Markdown, for somewhere else: a pull request's description, a chat, a
 * note. On the page it is read in the code; this is the one place it is all in one piece.
 */
export function coReviewMarkdown(r: CoReview, findings: Draft[]) {
  const section = (title: string, lines: string[]) => (lines.length ? [`## ${title}`, ...lines, ""] : []);
  const state = (d: Draft) =>
    d.proposal?.dismissed ? "dismissed" : d.proposal?.severity === "important" ? "important" : "";
  return [
    "# Co-review",
    "",
    ...(r.summary ? [r.summary, ""] : []),
    `Read ${r.covered.length} of ${r.files} files.`,
    "",
    ...section(
      "Findings",
      findings.map((d) => {
        const tag = state(d);
        return `- ${at(d.path, d.start ? d.end : null)}${tag ? ` (${tag})` : ""} ${d.body.trim().split("\n")[0]}`;
      }),
    ),
    ...section("How it is built", [
      ...(r.structure?.said ? [`- ${r.structure.said}`] : []),
      ...(r.structure?.notes ?? []).map((n) => `- ${at(n.path, n.line)} ${n.note}`.replace("-  ", "- ")),
    ]),
    ...section(
      "Read",
      r.covered.map((c) => `- ${at(c.path)} ${c.note}`),
    ),
    ...section(
      "Followed beyond the diff",
      r.traced.map(
        (t) => `- ${t.what}${t.evidence.length ? ` (${t.evidence.map((e) => `\`${e}\``).join(", ")})` : ""}`,
      ),
    ),
    ...section(
      "Checked, and fine",
      r.cleared.map((c) => `- ${at(c.path, c.line)} ${c.concern}: ${c.why}`),
    ),
    ...section(
      "Tests",
      (r.untested ?? []).map((u) => `- ${at(u.path)} ${u.what}`.replace("-  ", "- ")),
    ),
    ...section("Couldn't check", [
      ...r.unchecked.map((u) => `- ${at(u.path)} ${u.what}`.replace("-  ", "- ")),
      ...(r.unread.length ? [`- Didn't say it read ${r.unread.map((p) => at(p)).join(", ")}`] : []),
    ]),
  ]
    .join("\n")
    .trimEnd();
}
