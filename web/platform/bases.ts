import type { State } from "./state";
import type { Bases, GitHubState } from "./types";

/** The base a folder's uncommitted changes are against: the commit it is on. */
export const UNCOMMITTED = "HEAD";

/** A base as it is named on screen: a full commit by its first characters. */
export const baseName = (base: string) => (/^[0-9a-f]{40}$/.test(base) ? base.slice(0, 7) : base);

/** Where a review goes, in a list: `origin/main`, or that it is what isn't committed. */
export const baseLabel = (base: string) => (base === UNCOMMITTED ? "uncommitted changes" : baseName(base));

/**
 * The pull request's own base, when the review compares with another: where its diff starts isn't
 * where this one does. By commit, not by name: `main` and `origin/main` are often the same one.
 */
export function otherThanPullRequest(s: Pick<State, "github" | "data">): string | null {
  const pr = s.github?.status === "ready" ? s.github.pr : null;
  return pr?.base && pr.mergeBase && s.data && pr.mergeBase !== s.data.mergeBase ? pr.base : null;
}

export type BaseChoice = { base: string; group: "Suggested" | "Compared before" | "Branches"; note?: string };

/**
 * What a review can be compared with, the likeliest first and each once: its pull request's own
 * base, the default branch, what isn't committed, what this folder was compared with before, and
 * every branch, the latest first.
 */
export function baseChoices(bases: Bases, github: GitHubState | null): BaseChoice[] {
  const pr = bases.pullRequest ?? (github?.status === "ready" ? github.pr.base : null);
  const all: BaseChoice[] = [];
  if (pr) all.push({ base: pr, group: "Suggested", note: "the pull request's base" });
  if (bases.default) all.push({ base: bases.default, group: "Suggested", note: "default branch" });
  all.push({ base: UNCOMMITTED, group: "Suggested" });
  for (const base of bases.used) all.push({ base, group: "Compared before" });
  for (const base of bases.branches) all.push({ base, group: "Branches" });
  const seen = new Set<string>();
  return all.filter((c) => !seen.has(c.base) && seen.add(c.base));
}
