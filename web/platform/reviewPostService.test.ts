import { expect, test } from "bun:test";
import { NotificationService, type ToastManager } from "./notificationService";
import {
  canPostNow,
  onPullRequest,
  type ReviewPostApi,
  ReviewPostService,
  type ReviewPostSlice,
} from "./reviewPostService";
import type { State } from "./state";
import { Store } from "./store";
import type { Draft, GitHubState, PostResult } from "./types";

const draft = (id: string, body = "b") => ({ id, body, suggestion: null, path: "a.ts" }) as unknown as Draft;
const ready = { status: "ready", pr: { number: 7 }, viewer: "me" } as unknown as GitHubState;
const result = (r: Partial<PostResult>): PostResult => ({
  url: null,
  posted: [],
  asFileComments: [],
  failed: [],
  submitError: null,
  ...r,
});

function setUp(postReview: ReviewPostApi["postReview"], github: GitHubState = ready, saved = "") {
  const toasts: string[] = [];
  const manager = { add: (t: { title: string }) => void toasts.push(t.title) } as unknown as ToastManager;
  const store = new Store<ReviewPostSlice>({
    reviewSummary: "",
    reviewVerdict: "COMMENT",
    reviewWaiting: false,
    reviewPosting: false,
    postNow: {},
    github,
    drafts: [draft("a"), draft("b")],
    editing: null,
  });
  const sent: unknown[][] = [];
  const api = {
    postReview: (...args: Parameters<ReviewPostApi["postReview"]>) => {
      sent.push(args);
      return postReview(...args);
    },
  } as ReviewPostApi;
  let stored = saved;
  const moved: string[][] = [];
  /** Each composer closed, and whether what it said was kept. */
  const finished: boolean[] = [];
  const drafts = {
    readyToPost: async (only?: string[]) => only ?? ["a", "b"],
    finishEditing: (keep?: boolean) => void finished.push(!!keep),
  };
  const loads: string[] = [];
  const service = new ReviewPostService(
    store,
    api,
    drafts,
    { loadReview: async () => void loads.push("review") },
    { loadPullRequest: async () => void loads.push("pr") },
    new NotificationService(manager),
    {
      read: () => stored,
      write: (t) => {
        stored = t;
      },
    },
    (id) => ({ read: () => "", write: (t) => void moved.push([id, t]) }),
  );
  return { service, store, toasts, sent, loads, moved, finished, stored: () => stored };
}

test("comment now posts that one comment alone, with no verdict", async () => {
  const { service, store, toasts, sent, loads } = setUp(async () => result({ posted: ["a"], url: "u" }));
  await service.commentNow("a");
  expect(sent).toEqual([["COMMENT", "", ["a"], true]]);
  expect(store.get().postNow).toEqual({});
  // The thread loads before the pending card goes, so the comment is never nowhere.
  expect(loads).toEqual(["pr", "review"]);
  expect(toasts).toEqual(["Comment posted"]);
});

test("a comment GitHub doesn't take stays pending with the reason, and a retry clears it", async () => {
  let refuse = true;
  const { service, store } = setUp(async () =>
    refuse ? result({ failed: [{ id: "a", error: "line must be part of the diff" }] }) : result({ posted: ["a"] }),
  );
  await service.commentNow("a");
  expect(store.get().postNow).toEqual({ a: { error: "line must be part of the diff" } });
  expect(store.get().drafts.map((d) => d.id)).toEqual(["a", "b"]);
  refuse = false;
  await service.commentNow("a");
  expect(store.get().postNow).toEqual({});
});

test("a comment GitHub holds in a pending review isn't called posted: the review offers to submit it", async () => {
  const { service, store, toasts } = setUp(async () => result({ posted: ["a"], submitError: "Something went wrong" }));
  await service.commentNow("a");
  expect(store.get().reviewWaiting).toBe(true);
  expect(store.get().postNow).toEqual({});
  expect(toasts).toEqual([
    "GitHub has your comment in a pending review, but didn't publish it: Something went wrong Submit your review (⇧⌘↵) to publish it.",
  ]);
});

test("a network failure on comment now keeps the comment, with why", async () => {
  const { service, store } = setUp(async () => {
    throw new Error("You have a pending review on GitHub with 2 comments");
  });
  await service.commentNow("a");
  expect(store.get().postNow.a).toEqual({ error: "You have a pending review on GitHub with 2 comments" });
});

test("without a sign-in nothing is sent: the comment is pending, with the reason's first sentence", async () => {
  const { service, store, sent } = setUp(async () => result({}), {
    status: "unavailable",
    reason: "Not signed in to GitHub. The diff, your notes… work by git alone.",
  });
  await service.commentNow("a");
  expect(sent).toEqual([]);
  expect(store.get().postNow.a).toEqual({ error: "Not signed in to GitHub." });
});

test("submit posts every pending comment with the summary and verdict, then starts a new review", async () => {
  const { service, store, sent, toasts, stored } = setUp(async () => result({ posted: ["a", "b"], url: "u" }));
  service.setSummary("Looks good");
  service.setVerdict("APPROVE");
  expect(stored()).toBe("Looks good");
  await service.submit();
  expect(sent).toEqual([["APPROVE", "Looks good", ["a", "b"]]]);
  expect(store.get()).toMatchObject({ reviewSummary: "", reviewVerdict: "COMMENT", reviewPosting: false });
  expect(stored()).toBe("");
  expect(toasts).toEqual(["Review posted on #7"]);
});

test("a verdict GitHub refuses leaves the comments waiting there, and the summary as written", async () => {
  const { service, store } = setUp(async () => result({ posted: ["a", "b"], submitError: "Can not approve your own" }));
  service.setSummary("s");
  service.setVerdict("APPROVE");
  await service.submit();
  expect(store.get()).toMatchObject({ reviewWaiting: true, reviewSummary: "s", reviewVerdict: "APPROVE" });
  expect(store.get().reviewNotPosted?.said).toBe("Not published.");
});

test("a review that doesn't post says why in the box, keeps the summary, and the next try clears it", async () => {
  let refuse = true;
  const { service, store, toasts } = setUp(async () => {
    if (refuse) throw new Error("GitHub said this token can't review here.");
    return result({ posted: ["a"], url: "u" });
  });
  service.setSummary("Reads well");
  await service.submit();
  expect(store.get().reviewNotPosted).toEqual({
    said: "Not posted.",
    why: "GitHub said this token can't review here. Your text is kept.",
  });
  expect(store.get().reviewSummary).toBe("Reads well");
  expect(toasts).toEqual([]);
  refuse = false;
  await service.submit();
  expect(store.get().reviewNotPosted).toBeNull();
  expect(toasts).toEqual(["Review posted on #7"]);
});

test("submitting without GitHub says so in the box, with a way to sign in", async () => {
  const { service, store, sent, toasts } = setUp(async () => result({ posted: ["a"] }), {
    status: "unavailable",
    reason: "Not signed in to GitHub.",
  } as GitHubState);
  await service.submit();
  expect(sent).toEqual([]);
  expect(store.get().reviewNotPosted).toEqual({ said: "Not posted.", why: "Not signed in to GitHub.", signIn: true });
  expect(toasts).toEqual([]);
});

test("an approval posts with no comments; a bare comment with nothing in it doesn't", async () => {
  const { service, store, sent } = setUp(async () => result({}));
  store.set({ drafts: [] });
  await service.submit();
  expect(sent).toEqual([]);
  service.setVerdict("APPROVE");
  await service.submit();
  expect(sent).toEqual([["APPROVE", "", ["a", "b"]]]);
});

test("the summary goes to the same change's review on another base, and nothing is left behind", () => {
  const { service, moved, stored } = setUp(async () => result({}), ready, "Looks right");
  service.moveSummary("r2");
  expect([moved, stored()]).toEqual([[["r2", "Looks right"]], ""]);
  // None written: what may wait in the other review stays.
  const none = setUp(async () => result({}));
  none.service.moveSummary("r2");
  expect(none.moved).toEqual([]);
});

test("the summary saved in this browser comes back", () => {
  const { store } = setUp(async () => result({}), ready, "half written");
  expect(store.get().reviewSummary).toBe("half written");
});

test("a comment is pending only where nit can post it: a pull request it read, or one on GitHub a sign-in would read", () => {
  const web = (kind: string, pr: number | null) => ({ web: { kind, pr } }) as unknown as State["data"];
  const signedOut = { status: "unavailable", reason: "Not signed in to GitHub." } as State["github"];
  const ready = { status: "ready" } as State["github"];
  expect(onPullRequest({ github: ready, data: web("github", 7) })).toBe(true);
  expect(onPullRequest({ github: signedOut, data: web("github", 7) })).toBe(true);
  // nit doesn't post to GitLab, and a branch with no pull request has nowhere to post.
  expect(onPullRequest({ github: signedOut, data: web("gitlab", 7) })).toBe(false);
  expect(onPullRequest({ github: signedOut, data: web("github", null) })).toBe(false);
  // Posting one now needs the pull request read.
  expect(canPostNow({ github: ready })).toBe(true);
  expect(canPostNow({ github: signedOut })).toBe(false);
});

test("one post goes at a time: a comment and the review can't both send it", async () => {
  // The first post stays on its way until `land` is called.
  let land = () => {};
  const { service, sent } = setUp(
    () =>
      new Promise<PostResult>((done) => {
        land = () => done(result({ posted: ["a", "b"], url: "u" }));
      }),
  );
  const review = service.submit();
  await Promise.resolve();
  await Promise.resolve();
  // The review is posting: the card's own send does nothing.
  await service.commentNow("a");
  expect(sent).toHaveLength(1);
  land();
  await review;

  const comment = service.commentNow("a");
  await Promise.resolve();
  await Promise.resolve();
  // A comment is posting: the review waits its turn.
  await service.submit();
  expect(sent).toHaveLength(2);
  land();
  await comment;
});

test("comment now while another post is on its way leaves its composer open, and sends nothing", async () => {
  const { service, store, sent, finished } = setUp(async () => result({ posted: ["a"] }));
  store.set({ editing: "a", postNow: { b: "posting" } });
  await service.commentNow("a");
  expect(finished).toEqual([]);
  expect(sent).toEqual([]);
  store.set({ postNow: {} });
  await service.commentNow("a");
  expect(finished).toEqual([true]);
  expect(sent).toHaveLength(1);
});

test("a review that left comments behind doesn't send its summary and verdict again", async () => {
  let posts = 0;
  const { service, store, sent } = setUp(async () =>
    posts++ === 0
      ? result({ posted: ["a"], failed: [{ id: "b", error: "This line isn't in the diff" }], url: "u" })
      : result({ posted: ["b"], url: "u" }),
  );
  service.setSummary("Looks good");
  service.setVerdict("APPROVE");
  await service.submit();
  // The approval and its summary are up with the comment that posted.
  expect(store.get()).toMatchObject({ reviewSummary: "", reviewVerdict: "COMMENT" });
  expect(store.get().postNow.b).toEqual({ error: "This line isn't in the diff" });
  expect(store.get().reviewNotPosted?.said).toBe("1 of 2 comments didn't post.");
  store.set({ drafts: [draft("b")] });
  await service.submit();
  // The comment left behind goes as a plain comment, with nothing said twice.
  expect(sent[1].slice(0, 2)).toEqual(["COMMENT", ""]);
});

test("a retry looks for GitHub again before it says why not", async () => {
  const unreachable = { status: "unavailable", reason: "GitHub didn't answer." } as GitHubState;
  const { service, store, sent, loads } = setUp(async () => result({ posted: ["a"], url: "u" }), unreachable);
  await service.commentNow("a");
  expect(loads).toEqual(["pr"]);
  expect(sent).toEqual([]);
  expect(store.get().postNow.a).toEqual({ error: "GitHub didn't answer." });
  // GitHub is back by the retry: the reload finds it, and the comment goes.
  store.set({ github: ready });
  await service.commentNow("a");
  expect(sent).toEqual([["COMMENT", "", ["a"], true]]);
});

test("a summary and verdict changed while the review posts are kept for the next", async () => {
  let answer = (_: PostResult) => {};
  const { service, store } = setUp(
    () =>
      new Promise((resolve) => {
        answer = resolve;
      }),
  );
  service.setSummary("First");
  const posting = service.submit();
  await Promise.resolve();
  await Promise.resolve();
  service.setSummary("First, and more");
  service.setVerdict("APPROVE");
  answer(result({ posted: ["a", "b"] }));
  await posting;
  expect(store.get()).toMatchObject({ reviewSummary: "First, and more", reviewVerdict: "APPROVE" });
});
