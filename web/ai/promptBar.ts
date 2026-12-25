import type { AiRuns } from "../platform/api";
import type { Prefs } from "../platform/types";

/** What the composer is completing at the caret: a changed file after `@`, or a question after a leading `/`. */
export type Completing = { kind: "file" | "command"; query: string; from: number } | null;

/** The `@` or leading `/` word that ends at the caret, if the caret is at one. */
export function completingAt(text: string, caret: number): Completing {
  const before = text.slice(0, caret);
  const command = /^\/(\S*)$/.exec(before);
  if (command) return { kind: "command", query: command[1], from: 0 };
  const file = /(?:^|\s)@(\S*)$/.exec(before);
  if (file) return { kind: "file", query: file[1], from: caret - file[1].length - 1 };
  return null;
}

/** Up to `max` of `options` that hold the query, case ignored; those starting with it first. */
export function matching(options: string[], query: string, max = 6): string[] {
  const q = query.toLowerCase();
  const hits = options.filter((o) => o.toLowerCase().includes(q));
  const starts = (o: string) => o.toLowerCase().split("/").at(-1)?.startsWith(q) ?? false;
  return [...hits.filter(starts), ...hits.filter((o) => !starts(o))].slice(0, max);
}

/** `text` with the word being completed (from `from` to the caret) put back as `pick` and a space. */
export function completed(text: string, caret: number, from: number, pick: string) {
  const next = `${text.slice(0, from)}${pick} ${text.slice(caret)}`;
  return { text: next, caret: from + pick.length + 1 };
}

/** Which model answers, in a few words, or null when no AI is set up. */
export function modelLabel(ai: AiRuns | undefined, p: Prefs): string | null {
  switch (ai?.runs) {
    case "claude":
      return p.model === "default" ? "Claude" : `Claude ${p.model}`;
    case "codex":
      return p.codexModel ? `Codex ${p.codexModel}` : "Codex";
    case "acp":
      return [p.acpAgent || "Agent", p.acpModel].filter(Boolean).join(" ");
    case "nit":
      return p.nitModel || (ai.provider === "anthropic" || !ai.provider ? "Claude Opus" : ai.provider);
    default:
      return null;
  }
}
