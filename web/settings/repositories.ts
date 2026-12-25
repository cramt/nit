import type { RecentReview } from "../platform/api";

/** A repository Settings can show what's its own for: its latest review's id, and its name. */
export type Repository = { value: string; label: string };

/**
 * One entry a repository, newest first as nit remembers its reviews: each repository's latest
 * review, an archived one only when the repository has no other.
 */
export function repositories(reviews: RecentReview[]): Repository[] {
  const seen = new Map<string, Repository>();
  for (const r of [...reviews].sort((a, b) => Number(a.archived) - Number(b.archived))) {
    const name = r.repo ?? r.folder;
    if (!seen.has(name)) seen.set(name, { value: r.id, label: name });
  }
  return [...seen.values()];
}

/**
 * The repository `?repo=` names, as any of its reviews' ids (the menu bar passes the one it
 * shows); else the latest; null before nit has reviewed anything.
 */
export function picked(reviews: RecentReview[], repos: Repository[], wanted?: string): string | null {
  const asked = reviews.find((r) => r.id === wanted);
  const named = asked && repos.find((r) => r.label === (asked.repo ?? asked.folder));
  return named?.value ?? repos[0]?.value ?? null;
}
