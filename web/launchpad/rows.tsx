import { GitBranch, GitPullRequest } from "../ui/icons";

/**
 * What a row says about a review, on the Launchpad and in the menu bar panel. Kept apart from
 * both so the panel's page (menubar.tsx) loads these and not the Launchpad.
 */

export const RUNNING = {
  review: "Co-reviewing",
  ask: "Answering",
  guide: "Ordering the files",
  learn: "Reading past reviews",
  apply: "Applying comments",
};

export function ago(ms: number) {
  const m = Math.round((Date.now() - ms) / 60_000);
  if (m < 1) return "now";
  if (m < 60) return `${m}m`;
  if (m < 1440) return `${Math.round(m / 60)}h`;
  return `${Math.round(m / 1440)}d`;
}

/** The mark at the row's start: what it is, and whether it's live. */
export function Mark({ pr, live }: { pr: boolean; live: boolean }) {
  return (
    <span className={`relative flex size-4 shrink-0 items-center justify-center ${live ? "text-ink-2" : "text-ink-3"}`}>
      {pr ? <GitPullRequest width={16} height={16} /> : <GitBranch width={16} height={16} />}
      {live ? (
        <span
          title="Open in a tab"
          className="absolute -top-0.5 -right-0.5 size-1.5 rounded-full bg-green ring-2 ring-surface"
        />
      ) : null}
    </span>
  );
}
