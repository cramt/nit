import { expect, test } from "bun:test";
import type { CoReview, Draft } from "../platform/types";
import { coReviewMarkdown } from "./coReviewReport";

test("the co-review as Markdown has every part it holds, and none it doesn't", () => {
  const report = {
    files: 3,
    summary: "A rate is applied to every charge.",
    covered: [{ path: "src/pay.ts", note: "the rate" }],
    traced: [{ what: "followed pay's 2 callers", evidence: ["src/checkout.ts:5"] }],
    cleared: [{ path: "src/pay.ts", line: 22, concern: "divides by zero", why: "the rate is never 0", evidence: [] }],
    unchecked: [{ path: null, what: "the Lint check is still running" }],
    untested: [{ path: "src/pay.ts", what: "`pay` changed, and no test uses it." }],
    unread: ["src/legacy.ts"],
    structure: { said: "The lookup is written twice.", notes: [] },
  } as unknown as CoReview;
  const finding = (line: number, body: string, proposal: object) =>
    ({ path: "src/pay.ts", start: line, end: line, body, proposal }) as unknown as Draft;
  const text = coReviewMarkdown(report, [
    finding(13, "issue: rate is undefined.\n\nMore.", { severity: "important" }),
    finding(15, "nitpick: logs.", { severity: "nit", dismissed: true }),
  ]);
  expect(text).toBe(
    [
      "# Co-review",
      "",
      "A rate is applied to every charge.",
      "",
      "Read 1 of 3 files.",
      "",
      "## Findings",
      "- `src/pay.ts:13` (important) issue: rate is undefined.",
      "- `src/pay.ts:15` (dismissed) nitpick: logs.",
      "",
      "## How it is built",
      "- The lookup is written twice.",
      "",
      "## Read",
      "- `src/pay.ts` the rate",
      "",
      "## Followed beyond the diff",
      "- followed pay's 2 callers (`src/checkout.ts:5`)",
      "",
      "## Checked, and fine",
      "- `src/pay.ts:22` divides by zero: the rate is never 0",
      "",
      "## Tests",
      "- `src/pay.ts` `pay` changed, and no test uses it.",
      "",
      "## Couldn't check",
      "- the Lint check is still running",
      "- Didn't say it read `src/legacy.ts`",
    ].join("\n"),
  );
  // Nothing to say is said in three lines, not in empty headings; a report from before nit read
  // the tests has no untested at all.
  const bare = { files: 2, summary: null, covered: [], traced: [], cleared: [], unchecked: [], unread: [] };
  expect(coReviewMarkdown(bare as unknown as CoReview, [])).toBe("# Co-review\n\nRead 0 of 2 files.");
});
