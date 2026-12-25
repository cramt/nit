import { baseLabel } from "../platform/bases";

/**
 * The tab's title: which review this is, so several of nit's tabs can be told apart. A pull
 * request is named by its repository on GitHub (its folder is a worktree named after the
 * branch); a branch by the folder it is in.
 */
export function tabTitle(
  data: { repo: string; branch: string; base: string } | null,
  pr: { number: number; title: string; url: string } | null,
): string {
  if (!data) return "nit";
  if (pr) return `#${pr.number} ${pr.title} · ${pr.url.split("/").at(-3)}`;
  return `${data.branch} → ${baseLabel(data.base)} · ${data.repo.split("/").pop()}`;
}
