import type { Draft } from "../platform/types";

const where = (d: Draft) =>
  d.start === 0 ? "File" : d.start === d.end ? `Line ${d.end}` : `Lines ${d.start}–${d.end}`;

/**
 * All drafts as one Markdown document, grouped by file in review order, ready to paste into a
 * GitHub review or hand to an agent. Suggestions become GitHub `suggestion` blocks.
 */
export function draftsAsMarkdown(drafts: Draft[], order: string[]) {
  const rank = new Map(order.map((p, i) => [p, i]));
  const sorted = [...drafts].sort((a, b) => (rank.get(a.path) ?? 1e9) - (rank.get(b.path) ?? 1e9) || a.start - b.start);
  const out: string[] = [];
  let file = "";
  for (const d of sorted) {
    if (d.path !== file) {
      file = d.path;
      out.push(`### \`${file}\``, "");
    }
    out.push(`**${where(d)}${d.side === "deletions" ? " (removed code)" : ""}**`, "");
    if (d.body.trim()) out.push(d.body.trim(), "");
    if (d.suggestion !== null) {
      const fence = fenceFor(d.suggestion);
      out.push(`${fence}suggestion`, d.suggestion, fence, "");
    }
  }
  return `${out.join("\n").trimEnd()}\n`;
}

/**
 * The fence for a block that holds `text`: backticks, three at least and one more than the
 * longest run of them in the text, so nothing in it closes the block early.
 */
export function fenceFor(text: string) {
  const longest = Math.max(0, ...(text.match(/`+/g) ?? []).map((run) => run.length));
  return "`".repeat(Math.max(longest, 2) + 1);
}

const LABEL = /^\s*(nitpick|nit|question|blocking|suggestion|praise|issue|thought)\s*:\s*/i;

/** "nit: rename this" → label "nit", rest "rename this". */
export function splitLabel(body: string) {
  const m = body.match(LABEL);
  if (!m) return { label: null, rest: body };
  // The co-review writes the long word; it is the same label.
  const label = m[1].toLowerCase();
  return { label: label === "nitpick" ? "nit" : label, rest: body.slice(m[0].length) };
}

/**
 * A finding in a few words: its first sentence, without the label it opens with or Markdown's marks.
 * An underscore inside a word is the word's (`checks_off`), not emphasis.
 */
export function titleOf(body: string) {
  const text = splitLabel(body).rest.trim().split("\n")[0] ?? "";
  const sentence = /^.*?[.!?](?=\s|$)/.exec(text)?.[0] ?? text;
  return sentence.replace(/[`*]|(?<![\p{L}\p{N}])_+|_+(?![\p{L}\p{N}])/gu, "");
}
