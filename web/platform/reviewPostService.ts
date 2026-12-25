import { disposableTimeout } from "../base/async";
import type { api } from "./api";
import type { IDraftsService } from "./draftsService";
import type { IGitHubService } from "./gitHubService";
import { createServiceId } from "./instantiation";
import type { INotificationService } from "./notificationService";
import type { IReviewService } from "./reviewService";
import type { State } from "./state";
import type { IStore } from "./store";
import type { ReviewEvent } from "./types";

/** The store's fields this service owns (the review being written), and what it reads. */
export type ReviewPostSlice = Pick<
  State,
  "reviewSummary" | "reviewVerdict" | "reviewWaiting" | "reviewPosting" | "postNow" | "github" | "drafts" | "editing"
> &
  Partial<Pick<State, "settingsOpen" | "settingsSection" | "reviewOpen" | "reviewNotPosted">>;

/**
 * Posting to the pull request, the way GitHub does it: a comment now, on its own, or every
 * pending comment together as a review with a summary and a verdict. The review sheet and the
 * pull request panel share one review in progress: its summary, its verdict, whether it posts.
 */
export interface IReviewPostService {
  setSummary(text: string): void;
  setVerdict(event: ReviewEvent): void;
  /** The summary you are writing goes to the review `id`, of the same change on another base. */
  moveSummary(id: string): void;
  /**
   * Posts this one comment at once. One that doesn't post stays pending with the reason
   * (`postNow`), to retry or to post with the review; its text is never lost.
   */
  commentNow(id: string): Promise<void>;
  /** Posts the pending comments, the summary and the verdict as one review. */
  submit(): Promise<void>;
}

export const IReviewPostService = createServiceId<IReviewPostService>("reviewPostService");

/** What the service asks of nit's server. */
export type ReviewPostApi = Pick<typeof api, "postReview">;

/** Where the summary is kept while you write it, so a reload doesn't lose it. */
export type SummaryStore = { read(): string; write(text: string): void };

/** The summary in this browser's storage, by review; storage that's blocked keeps it for this visit. */
export function browserSummaryStore(key: string): SummaryStore {
  return {
    read: () => {
      try {
        return localStorage.getItem(key) ?? "";
      } catch {
        return "";
      }
    },
    write: (text) => {
      try {
        if (text) localStorage.setItem(key, text);
        else localStorage.removeItem(key);
      } catch {}
    },
  };
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
const message = (e: unknown, fallback: string) => (e instanceof Error && e.message ? e.message : fallback);

/**
 * The review is on a pull request nit posts to: one it has read, or one on GitHub that git found
 * and a sign-in would read. A comment there is pending until it posts. On a host nit can't post
 * to (GitLab, Gitea, Bitbucket) a comment is a draft, as in a local review.
 */
export const onPullRequest = (s: Pick<State, "github" | "data">) =>
  s.github?.status === "ready" || (!!s.data?.web?.pr && s.data.web.kind === "github");

/** nit has read the pull request, so a comment can post on its own now. */
export const canPostNow = (s: Pick<State, "github">) => s.github?.status === "ready";

/** A post is on its way: a comment on its own, or the review. One goes at a time. */
export const isPosting = (s: Pick<State, "reviewPosting" | "postNow">) =>
  s.reviewPosting || Object.values(s.postNow).includes("posting");

/** How long a post waits for the pull request to be read again before it goes on without it. */
const RELOAD_WAIT_MS = 5000;
/** `work`, or `ms` later if it hasn't ended by then: what waits on it goes on either way. */
function within(work: Promise<unknown>, ms: number) {
  return new Promise<void>((done) => {
    const timer = disposableTimeout(done, ms);
    const end = () => {
      timer.dispose();
      done();
    };
    work.then(end, end);
  });
}

/** Whether a draft posts: yours (not an AI proposal waiting for you), with something in it. */
export const postable = (d: State["drafts"][number]) => !d.proposal && (d.body.trim() !== "" || d.suggestion !== null);

export class ReviewPostService implements IReviewPostService {
  constructor(
    private readonly _state: IStore<ReviewPostSlice>,
    private readonly _api: ReviewPostApi,
    private readonly _drafts: Pick<IDraftsService, "readyToPost" | "finishEditing">,
    private readonly _review: Pick<IReviewService, "loadReview">,
    private readonly _gitHub: Pick<IGitHubService, "loadPullRequest">,
    private readonly _notifications: INotificationService,
    private readonly _summary: SummaryStore,
    private readonly _summaryOf: (id: string) => SummaryStore,
    /** A review was posted whole. */
    private readonly _onDidPost: () => void = () => {},
  ) {
    const saved = _summary.read();
    if (saved) _state.set({ reviewSummary: saved });
  }

  setSummary(text: string) {
    this._state.set({ reviewSummary: text });
    this._summary.write(text);
  }

  setVerdict(event: ReviewEvent) {
    this._state.set({ reviewVerdict: event });
  }

  moveSummary(id: string) {
    const text = this._state.get().reviewSummary;
    if (!text) return;
    this._summaryOf(id).write(text);
    this._summary.write("");
  }

  private _setPostNow(id: string, to: "posting" | { error: string } | null) {
    this._state.set((s) => {
      const { [id]: _, ...rest } = s.postNow;
      return { postNow: to ? { ...rest, [id]: to } : rest };
    });
  }

  async commentNow(id: string) {
    // One post at a time: a comment sent while the review (or another comment) is on its way
    // could reach GitHub twice. Its composer stays open meanwhile; the buttons and keys wait too.
    if (isPosting(this._state.get())) return;
    if (this._state.get().editing === id) this._drafts.finishEditing(true);
    const s = this._state.get();
    const draft = s.drafts.find((d) => d.id === id);
    // Left empty, finishing removed it: nothing to post.
    if (!draft || !postable(draft)) return;
    this._setPostNow(id, "posting");
    if (s.github?.status !== "ready") {
      // GitHub didn't answer a moment ago, or this is a retry: look once more before saying why not.
      await within(this._gitHub.loadPullRequest(true), RELOAD_WAIT_MS);
      const gh = this._state.get().github;
      if (gh?.status !== "ready") {
        // The card says why: the reason's first sentence is enough there.
        const why = gh?.status === "unavailable" ? (gh.reason.match(/^.*?[.!?](?=\s|$)/)?.[0] ?? gh.reason) : null;
        this._setPostNow(id, { error: why ?? "nit hasn't reached GitHub yet." });
        return;
      }
    }
    try {
      const [saved] = await this._drafts.readyToPost([id]).catch(() => {
        throw new Error("nit couldn't save the comment, so it wasn't posted. Is nit still running?");
      });
      if (!saved) return this._setPostNow(id, null);
      const r = await this._api.postReview("COMMENT", "", [saved], true);
      const failed = r.failed.find((f) => f.id === id);
      if (!r.posted.includes(id)) {
        this._setPostNow(id, { error: failed?.error ?? r.submitError ?? "GitHub didn't take it." });
        return;
      }
      // Its thread first, then the pending card goes: no moment with the comment nowhere. Not
      // for long: GitHub has the comment already, whatever becomes of reading it back.
      await within(this._gitHub.loadPullRequest(true), RELOAD_WAIT_MS);
      await this._review.loadReview();
      this._setPostNow(id, null);
      // GitHub took it into a pending review and didn't publish it: it is no longer here, so
      // the review box offers to submit what waits there.
      if (r.submitError) {
        this._state.set({ reviewWaiting: true });
        this._notifications.error(
          `GitHub has your comment in a pending review, but didn't publish it: ${r.submitError} Submit your review (⇧⌘↵) to publish it.`,
        );
        return;
      }
      const url = r.url;
      this._notifications.notify(
        r.asFileComments.length ? "Comment posted, as a file comment that names the line" : "Comment posted",
        url ? { label: "Open", run: () => window.open(url, "_blank", "noopener") } : undefined,
      );
    } catch (e) {
      this._setPostNow(id, { error: message(e, "Couldn't post the comment.") });
    }
  }

  /** The summary and the verdict that were posted go; what was written since is yours to post. */
  private _clearPosted(posted: Pick<ReviewPostSlice, "reviewSummary" | "reviewVerdict">) {
    const now = this._state.get();
    if (now.reviewSummary === posted.reviewSummary) this.setSummary("");
    if (now.reviewVerdict === posted.reviewVerdict) this._state.set({ reviewVerdict: "COMMENT" });
  }

  async submit() {
    const s = this._state.get();
    const gh = s.github;
    // What the box says stays the box's: the summary as typed is never cleared by a failure.
    const kept = s.reviewSummary.trim() ? " Your text is kept." : "";
    if (gh?.status !== "ready") {
      this._state.set({
        reviewNotPosted: {
          said: "Not posted.",
          why: `${gh?.status === "unavailable" ? gh.reason : "nit hasn't reached GitHub yet."}${kept}`,
          signIn: true,
        },
      });
      return;
    }
    const count = s.drafts.filter(postable).length;
    const nothing = !count && !s.reviewWaiting && !s.reviewSummary.trim() && s.reviewVerdict === "COMMENT";
    if (isPosting(s) || nothing) return;
    // A composer left open posts as it stands: what is typed after would be a second comment.
    this._drafts.finishEditing();
    this._state.set({ reviewPosting: true, reviewNotPosted: null });
    try {
      // The comments on screen, saved as they stand: nit posts those, not whatever it holds.
      const ids = await this._drafts.readyToPost().catch(() => {
        throw new Error("nit couldn't save your comments, so nothing was posted. Is nit still running?");
      });
      const r = await this._api.postReview(s.reviewVerdict, s.reviewSummary, ids);
      // The threads first, then the pending cards go: no moment with the comments nowhere.
      await within(this._gitHub.loadPullRequest(true), RELOAD_WAIT_MS);
      await this._review.loadReview();
      // GitHub took the comments and refused the verdict: they wait in your pending review
      // there, and submitting again (with another verdict) publishes them.
      this._state.set({ reviewWaiting: !!r.submitError });
      if (r.submitError) {
        this._state.set({
          reviewNotPosted: {
            said: "Not published.",
            why: `GitHub holds your comments in a pending review: ${r.submitError} Pick another verdict and submit again.`,
          },
        });
      } else if (r.failed.length) {
        // What GitHub took is up, summary and verdict with it: they are not sent a second time
        // with the comments that are left.
        this._clearPosted(s);
        for (const f of r.failed) this._setPostNow(f.id, { error: f.error });
        this._state.set({
          reviewNotPosted: {
            said: `${r.failed.length} of ${plural(r.failed.length + r.posted.length, "comment")} didn't post.`,
            why: "They're still pending, each saying why.",
          },
        });
      } else {
        this._clearPosted(s);
        this._state.set({ reviewOpen: false });
        const url = r.url;
        this._notifications.notify(
          r.asFileComments.length
            ? `Review posted · ${r.asFileComments.length} as file comments`
            : `Review posted on #${gh.pr.number}`,
          url ? { label: "Open", run: () => window.open(url, "_blank", "noopener") } : undefined,
        );
        this._onDidPost();
      }
    } catch (e) {
      this._state.set({ reviewNotPosted: { said: "Not posted.", why: `${message(e, "nit didn't answer.")}${kept}` } });
    } finally {
      this._state.set({ reviewPosting: false });
    }
  }
}
