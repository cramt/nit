import type { ReactNode } from "react";
import { IReviewPostService, isPosting, postable } from "../platform/reviewPostService";
import { setState, useStore } from "../platform/state";
import type { GitHubState, MyReview, ReviewEvent } from "../platform/types";
import { useService } from "../platform/useService";
import { Button, ButtonKey } from "../ui/Button";
import { Choices } from "../ui/Choices";
import { ChatLines, CheckCircle, OpenNewWindow, WarningTriangle, XmarkCircle } from "../ui/icons";
import { Tooltip } from "../ui/Tooltip";
import { ago } from "./Comments";
import { openSheet } from "./sheets";

type Ready = Extract<GitHubState, { status: "ready" }>;

const VERDICTS: { value: ReviewEvent; label: string }[] = [
  { value: "COMMENT", label: "Comment" },
  { value: "APPROVE", label: "Approve" },
  { value: "REQUEST_CHANGES", label: "Request changes" },
];

/** The pull request's author is you: GitHub takes only a comment from its author. */
export const ownPullRequest = (gh: Ready) => !!gh.author && gh.author.login === gh.viewer;

/** How many of your comments a review would post: yours, with something in them. */
export const usePendingCount = () => useStore((s) => s.drafts.filter(postable).length);

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/**
 * Your review in progress, the same in the review sheet and the pull request panel: a summary, a
 * verdict, and Submit with the pending comments that go with it. ⌘↵ anywhere in it submits.
 */
export function ReviewSubmit({ gh, pending }: { gh: Ready; pending?: ReactNode }) {
  const post = useService(IReviewPostService);
  const summary = useStore((s) => s.reviewSummary);
  const chosen = useStore((s) => s.reviewVerdict);
  const posting = useStore((s) => s.reviewPosting);
  const waiting = useStore((s) => s.reviewWaiting);
  const notPosted = useStore((s) => s.reviewNotPosted);
  // A comment posting on its own: the review waits its turn, so nothing reaches GitHub twice.
  const busy = useStore(isPosting) && !posting;
  const count = usePendingCount();
  const own = ownPullRequest(gh);
  // Your own pull request takes only a comment: what was picked before doesn't stand.
  const event = own ? "COMMENT" : chosen;
  const nothing = !count && !waiting && !summary.trim() && event === "COMMENT";
  // Why Submit does nothing yet, or what holds the review: said on the button, not under it.
  const why = busy
    ? "A comment is posting: submit once it is up"
    : waiting
      ? "GitHub holds your comments in a pending review: submit with another verdict to publish them"
      : nothing
        ? own
          ? "Write a summary to comment"
          : "Write a summary, or pick Approve or Request changes"
        : null;
  const submit = () => {
    if (own && chosen !== "COMMENT") post.setVerdict("COMMENT");
    void post.submit();
  };
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: ⌘↵ submits from anywhere in the box
    <div
      className="space-y-2.5"
      onKeyDown={(e) => {
        // Not with Shift: that is the review sheet's own key, and it must not publish a review.
        if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key === "Enter") {
          e.preventDefault();
          e.stopPropagation();
          submit();
        }
      }}
    >
      <textarea
        value={summary}
        onChange={(e) => post.setSummary(e.target.value)}
        placeholder="Leave a summary (optional)"
        aria-label="Review summary"
        rows={2}
        className="block max-h-48 min-h-[3.25rem] w-full resize-none [field-sizing:content] rounded-control bg-field px-3 py-2 text-body text-ink inset-ring inset-ring-line outline-none placeholder:text-ink-3 focus:shadow-focus-field"
      />
      {/* The marks line up with the summary's edge; the picked one's wash hangs past it. */}
      <div className="-mx-2">
        <Choices
          name="verdict"
          label="Verdict"
          value={event}
          onChange={(v) => post.setVerdict(v)}
          options={VERDICTS.map((v) => ({ ...v, disabled: own && v.value !== "COMMENT" }))}
        />
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Tooltip label={why ?? "Post the summary, the verdict and every pending comment"} keys="Mod+Enter" side="top">
          <Button
            tone="primary"
            className="ml-auto"
            onClick={submit}
            loading={posting}
            disabled={busy || nothing}
            explained
          >
            {notPosted ? "Try again" : "Submit review"} <ButtonKey tone="primary">⌘↵</ButtonKey>
          </Button>
        </Tooltip>
      </div>
      {/* A verdict picked elsewhere (the palette's Approve…) that this pull request can't take. */}
      {own && chosen !== "COMMENT" ? (
        <output className="block text-caption text-pretty text-ink-2">
          {chosen === "APPROVE"
            ? "You can't approve your own pull request"
            : "You can't request changes on your own pull request"}
          : GitHub takes only a comment from its author.
        </output>
      ) : null}
      {notPosted ? (
        <p role="alert" className="flex items-baseline gap-2 text-caption text-pretty text-ink-2">
          <span aria-hidden className="size-1.5 shrink-0 translate-y-[-1px] rounded-full bg-red" />
          <span>
            <span className="font-medium text-ink">{notPosted.said}</span> {notPosted.why}
            {notPosted.signIn ? (
              <>
                {" "}
                <button
                  type="button"
                  onClick={() => setState({ settingsOpen: true, settingsSection: "github" })}
                  className="text-accent-ink hover:underline"
                >
                  Sign in
                </button>
              </>
            ) : null}
          </span>
        </p>
      ) : null}
      <p className="flex min-h-5 flex-wrap items-center gap-x-1.5 text-caption text-ink-3">
        <span>{waiting ? "Held on GitHub" : count ? plural(count, "pending comment") : "No pending comments"}</span>
        {pending}
        {own ? (
          <Tooltip label="GitHub takes a comment from a pull request's author, not an approval or a request for changes">
            <span>· Your pull request: comment only</span>
          </Tooltip>
        ) : null}
      </p>
    </div>
  );
}

const MINE: Record<MyReview["state"], { icon: ReactNode; said: string }> = {
  APPROVED: { icon: <CheckCircle width={14} height={14} className="text-green" />, said: "You approved" },
  CHANGES_REQUESTED: {
    icon: <XmarkCircle width={14} height={14} className="text-red" />,
    said: "You requested changes",
  },
  COMMENTED: { icon: <ChatLines width={14} height={14} className="text-ink-3" />, said: "You commented" },
  DISMISSED: {
    icon: <WarningTriangle width={14} height={14} className="text-orange" />,
    said: "Your review was dismissed",
  },
};

const DECISION = {
  APPROVED: { label: "Approved", dot: "bg-green" },
  CHANGES_REQUESTED: { label: "Changes requested", dot: "bg-red" },
  REVIEW_REQUIRED: { label: "Review required", dot: "bg-orange" },
} as const;

/** What the reviews add up to so far, where the branch's rules ask for them. */
export function Decision({ gh }: { gh: Ready }) {
  const decision = gh.decision ? DECISION[gh.decision] : null;
  return decision ? (
    <span className="flex items-center gap-1.5 text-caption text-ink-2">
      <span className={`size-1.5 rounded-full ${decision.dot}`} aria-hidden />
      {decision.label}
    </span>
  ) : null;
}

/** Your last review on GitHub, linked to it. */
export function MyReviewLine({ gh }: { gh: Ready }) {
  const mine = gh.myReview ? MINE[gh.myReview.state] : null;
  return (
    <div className="flex min-h-6 items-center text-body text-ink-2">
      {mine && gh.myReview ? (
        <a
          href={gh.myReview.url}
          target="_blank"
          rel="noreferrer noopener"
          className="flex items-center gap-1.5 rounded-control hover:text-ink"
        >
          {mine.icon}
          {mine.said}
          {gh.myReview.at ? <span className="text-ink-3">{ago(gh.myReview.at)}</span> : null}
          <OpenNewWindow width={12} height={12} className="text-ink-3" />
        </a>
      ) : (
        <span className="text-ink-3">You haven't reviewed it yet.</span>
      )}
    </div>
  );
}

/** From the panel to the comments it would post: the review sheet. */
export function ShowPending() {
  const count = usePendingCount();
  return count ? (
    <button type="button" onClick={() => openSheet("review")} className="text-accent-ink hover:underline">
      Show them
    </button>
  ) : null;
}
