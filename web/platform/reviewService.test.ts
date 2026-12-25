import { expect, test } from "bun:test";
import { QueryClient } from "@tanstack/react-query";
import { Emitter } from "../base/event";
import { hashText } from "../base/hash";
import { linesUp } from "./lines";
import { NotificationService, type ToastManager } from "./notificationService";
import { patchParts } from "./patchFiles";
import type { IPreferencesService } from "./preferencesService";
import type { ReviewApi, ReviewSlice } from "./reviewService";
import { Store } from "./store";
import { DEFAULT_PREFS, type Draft, type ReviewData } from "./types";

// The review reads its queries from platform/query, which reads the page's address (api.ts) and the
// window's width (the store's initial layout) as it loads. The first load also waits for a paint.
Object.assign(globalThis, {
  location: { pathname: "/" },
  matchMedia: () => ({ matches: false, addEventListener() {} }),
  requestAnimationFrame: (run: () => void) => setTimeout(run, 0),
  cancelAnimationFrame: (handle: number) => clearTimeout(handle),
});
const { ReviewService } = await import("./reviewService");
// Only the store's initial layout needed it; the theme tests in this run read their own.
Reflect.deleteProperty(globalThis, "matchMedia");
const wait = (ms = 10) => new Promise((resolve) => setTimeout(resolve, ms));

const PATCH = `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -1,3 +1,3 @@
 one
-two
+TWO
 three
diff --git a/b.ts b/b.ts
--- a/b.ts
+++ b/b.ts
@@ -10,2 +10,2 @@
-ten
+TEN
 eleven
`;

const draft = (id: string, updatedAt: number, body = id): Draft =>
  ({ id, path: "a.ts", side: "additions", start: 2, end: 2, body, updatedAt, suggestion: null }) as unknown as Draft;

/** Each patch a review was answered with, by fingerprint: what its parts and whole are fetched by. */
const patches = new Map<string, string>();

/** The review with this patch: sent with the file list, or (`big`) fetched apart. */
const reviewData = (patch: string, drafts: Draft[] = [], big = false): ReviewData => ({
  web: null,
  repo: "r",
  branch: "b",
  base: "main",
  baseAssumed: false,
  mergeBase: "x",
  files: patchParts(patch).map(({ text: _, ...file }) => file),
  patch: big ? null : patch,
  same: false,
  seen: 1,
  rev: patches.set(hashText(patch), patch) && hashText(patch),
  drafts,
  categories: {},
  viewed: [],
  changedSinceViewed: [],
  asks: [],
  guide: null,
  coreview: null,
});

function emptyState(): ReviewSlice {
  return {
    data: null,
    loading: [],
    error: null,
    files: [],
    current: 0,
    rev: "",
    cursor: null,
    quietCursor: null,
    anchor: null,
    editing: null,
    focused: null,
    fullFiles: new Set(),
    drafts: [],
    viewed: new Set(),
    changedSinceViewed: new Set(),
    categories: {},
    asks: [],
    stale: null,
    browse: null,
    peek: null,
    overlay: null,
    searchOpen: false,
    view: "review",
    suggesting: null,
    prefs: { ...DEFAULT_PREFS },
    sinceViewed: null,
  };
}

function setUp(answers: { review: () => Promise<ReviewData>; whole?: (patch: string) => Promise<string> }) {
  const store = new Store<ReviewSlice>(emptyState());
  const hiddenChanges = new Emitter<void>();
  const preferences = { onDidChangeHiddenChanges: hiddenChanges.event } as unknown as IPreferencesService;
  const asked: string[] = [];
  const api = {
    reviewSteps: async (_hide: string[], onStep: (e: { start?: string; done?: string }) => void) => {
      asked.push("steps");
      onStep({ start: "Reading the diff" });
      onStep({ done: "Reading the diff" });
      return answers.review();
    },
    review: async (_hide: string[], have?: string) => {
      asked.push(have ? `review have ${have}` : "review");
      const data = await answers.review();
      return data.rev === have ? { ...data, same: true, files: [], patch: null } : data;
    },
    reviewParts: async (rev: string, at: number[]) => {
      asked.push(`parts ${at}`);
      const parts = patchParts(patches.get(rev) ?? "");
      return at.map((i) => parts[i]?.text ?? null);
    },
    reviewPatch: async (rev: string) => {
      asked.push("patch");
      const patch = patches.get(rev) ?? "";
      return answers.whole ? answers.whole(patch) : patch;
    },
    refresh: async () => ({}),
    deleteAsk: async () => ({}),
  } as unknown as ReviewApi;
  const unsaved = new Set<string>();
  const toasts: string[] = [];
  const manager = { add: (t: { title: string }) => void toasts.push(t.title) } as unknown as ToastManager;
  const queries = new QueryClient();
  const review = new ReviewService(
    store,
    api,
    queries,
    new NotificationService(manager),
    preferences,
    { unsaved, deleted: new Set() },
    { loadPullRequest: async () => void asked.push("pull request") },
  );
  return { review, store, asked, hiddenChanges, unsaved, toasts, queries };
}

test("files marked while the review loads again keep their marks, whatever the answer says", async () => {
  let load = async () => ({ ...reviewData(PATCH), viewed: ["a.ts"], changedSinceViewed: ["b.ts"] });
  const { review, store } = setUp({ review: () => load() });
  await review.loadReview();
  load = async () => {
    // Marked in nit or on GitHub after the server read its marks.
    store.set({ viewed: new Set(["b.ts"]) });
    return { ...reviewData(PATCH), viewed: ["a.ts"], changedSinceViewed: ["b.ts"] };
  };
  await review.loadReview({ quiet: true });
  expect([...store.get().viewed]).toEqual(["b.ts"]);
  expect(store.get().changedSinceViewed.size).toBe(0);
  // Nothing marked meanwhile: the server's answer stands.
  load = async () => ({ ...reviewData(PATCH), viewed: [], changedSinceViewed: ["b.ts"] });
  await review.loadReview({ quiet: true });
  expect(store.get().viewed.size).toBe(0);
  expect([...store.get().changedSinceViewed]).toEqual(["b.ts"]);
});

test("the first load runs once however often it is asked, reports its steps, and puts the cursor on the first change", async () => {
  const { review, store, asked } = setUp({ review: async () => reviewData(PATCH) });
  await Promise.all([review.loadReview(), review.loadReview()]);
  expect(asked).toEqual(["steps"]);
  const s = store.get();
  expect(s.files.map((f) => f.name)).toEqual(["a.ts", "b.ts"]);
  expect(s.loading.map((step) => [step.label, step.done])).toEqual([
    ["Reading the diff", true],
    ["Laying out 2 files", false],
  ]);
  expect(s.cursor).toEqual({ side: "deletions", line: 2 });
  review.openFile(1);
  expect(store.get().cursor).toEqual({ side: "deletions", line: 10 });
  review.moveCursor(1, true);
  expect(review.getSelection()).toEqual({ side: "additions", start: 10, end: 10 });
  review.dispose();
});

test("an opened file's cursor isn't drawn until it moves, and a click on its own line draws it", async () => {
  const { review, store } = setUp({ review: async () => reviewData(PATCH) });
  await review.loadReview();
  const quiet = () => store.get().cursor === store.get().quietCursor;
  review.openFile(1);
  expect(quiet()).toBe(true);
  review.moveCursor(1);
  expect(quiet()).toBe(false);
  const at = store.get().cursor as { side: "additions" | "deletions"; line: number };
  store.set({ quietCursor: at }); // a click elsewhere
  review.setSelection(at, at); // the same line number, clicked
  expect(quiet()).toBe(false);
  expect(store.get().cursor).toEqual(at);
  review.dispose();
});

test("a reload that answers after a newer one is dropped, and an unsaved local draft outlives it", async () => {
  let answer = 0;
  const gates: (() => void)[] = [];
  const { review, store, unsaved } = setUp({
    review: () => {
      const n = ++answer;
      return new Promise((resolve) =>
        gates.push(() => resolve({ ...reviewData(PATCH, n === 1 ? [] : [draft("x", 1, "old")]), repo: `answer ${n}` })),
      );
    },
  });
  const first = review.loadReview();
  gates.shift()?.();
  await first;
  store.set({ drafts: [draft("x", 5, "mine")] });
  unsaved.add("x");
  const older = review.loadReview();
  const newer = review.loadReview();
  gates[1]();
  await newer;
  gates[0]();
  await older;
  expect(store.get().data?.repo).toBe("answer 3");
  expect(store.get().drafts.map((d) => d.body)).toEqual(["mine"]);
  review.dispose();
});

test("a change to what the diff leaves out reads the review again", async () => {
  const { review, store, asked, hiddenChanges } = setUp({ review: async () => reviewData(PATCH) });
  await review.loadReview();
  hiddenChanges.fire();
  await wait();
  expect(asked).toEqual(["steps", `review have ${store.get().rev}`]);
  review.dispose();
  hiddenChanges.fire();
  await wait();
  expect(asked).toHaveLength(2);
});

test("a cursor made quiet stays where it is, undrawn, through a reload, and the comment being written stays open", async () => {
  const { review, store } = setUp({ review: async () => reviewData(PATCH) });
  await review.loadReview();
  review.moveCursor(1);
  // Esc quieted the line; a reply is being written when something reloads the review.
  const at = store.get().cursor;
  store.set({ quietCursor: at, editing: "reply-1" });
  await review.loadReview();
  expect(store.get().cursor).toBe(at);
  expect(store.get().quietCursor).toBe(at);
  expect(store.get().editing).toBe("reply-1");
  // A cursor on a line the file no longer shows waits on the nearest one, and the comment stays open.
  store.set({ cursor: { side: "additions", line: 9999 } });
  await review.loadReview();
  const last = store.get().cursor;
  expect(last?.line).not.toBe(9999);
  expect(store.get().quietCursor).toBe(last);
  review.moveCursor(1);
  expect(store.get().cursor?.line).toBe(last?.line as number); // no line further down
  expect(store.get().editing).toBe("reply-1");
  review.dispose();
});

test("a refresh whose reload fails says so and leaves the review marked out of date", async () => {
  let fails = false;
  const { review, store, toasts } = setUp({
    review: async () => {
      if (fails) throw new Error("nit stopped");
      return reviewData(PATCH);
    },
  });
  await review.loadReview();
  fails = true;
  store.set({ stale: { commits: 0, forcePushed: false, baseMoved: false, files: true, seen: 1 } });
  await review.refreshFromCode();
  expect(store.get().stale).not.toBeNull();
  expect(toasts).toEqual(["Couldn't reload the review: nit stopped"]);
  fails = false;
  await review.refreshFromCode();
  expect(store.get().stale).toBeNull();
  review.dispose();
});

test("a refresh reads GitHub's comments again once the review is up to the code, so they sit on its lines", async () => {
  let fails = false;
  const { review, store, asked } = setUp({
    review: async () => {
      if (fails) throw new Error("nit stopped");
      return reviewData(PATCH);
    },
  });
  await review.loadReview();
  store.set({ stale: { commits: 1, forcePushed: false, baseMoved: false, files: true, seen: 1 } });
  fails = true;
  await review.refreshFromCode();
  expect(asked).not.toContain("pull request");
  fails = false;
  await review.refreshFromCode();
  expect(asked.at(-1)).toBe("pull request");
  review.dispose();
});

test("n and p go on to the next file's first change and back to the previous file's last, round the review's ends", async () => {
  const three = `${PATCH}diff --git a/c.ts b/c.ts
--- a/c.ts
+++ b/c.ts
@@ -1,5 +1,5 @@
-one
+ONE
 two
 three
-four
+FOUR
 five
`;
  const { review, store } = setUp({ review: async () => reviewData(three) });
  await review.loadReview();
  const where = () => [store.get().current, store.get().cursor?.line];
  expect(where()).toEqual([0, 2]);
  review.jumpToChange(1);
  expect(where()).toEqual([1, 10]);
  review.jumpToChange(1);
  expect(where()).toEqual([2, 1]);
  review.jumpToChange(1);
  expect(where()).toEqual([2, 4]);
  review.jumpToChange(1); // the review's end: round to its start
  expect(where()).toEqual([0, 2]);
  review.jumpToChange(-1); // and back round to its last change
  expect(where()).toEqual([2, 4]);
  review.jumpToChange(-1);
  expect(where()).toEqual([2, 1]);
  review.jumpToChange(-1);
  expect(where()).toEqual([1, 10]);
  // A cursor made quiet is drawn again where it lands.
  store.set({ quietCursor: store.get().cursor });
  review.jumpToChange(-1);
  expect(where()).toEqual([0, 2]);
  expect(store.get().cursor).not.toBe(store.get().quietCursor);
  review.dispose();
});

test("a refresh asked for with nothing out of date and nothing changed says the review is up to date", async () => {
  let patch = PATCH;
  const { review, store, toasts } = setUp({ review: async () => reviewData(patch) });
  await review.loadReview();
  await review.refreshFromCode();
  expect(toasts).toEqual(["Already up to date"]);
  // Something changed: the diff shows it, and nothing is said.
  patch = PATCH.replace("TEN", "TEN!");
  await review.refreshFromCode();
  // Out of date: the bar that said so goes.
  store.set({ stale: { commits: 0, forcePushed: false, baseMoved: false, files: true, seen: 1 } });
  await review.refreshFromCode();
  expect(toasts).toEqual(["Already up to date"]);
  review.dispose();
});

test("a reload no one asked for fails quietly, marks the review out of date, and clears the mark once it works", async () => {
  let fails = false;
  const { review, store, toasts } = setUp({
    review: async () => {
      if (fails) throw new Error("nit stopped");
      return reviewData(PATCH);
    },
  });
  await review.loadReview();
  fails = true;
  await review.loadReview({ quiet: true });
  expect(toasts).toEqual([]);
  expect(store.get().stale).not.toBeNull();
  fails = false;
  await review.loadReview({ quiet: true });
  expect(store.get().stale).toBeNull();
  review.dispose();
});

test("a big patch shows its first file from its part, opens another once its part is in, and takes the rest after", async () => {
  const big = `${PATCH}diff --git a/c.ts b/c.ts
--- a/c.ts
+++ b/c.ts
@@ -5,2 +5,2 @@
 five
-six
+SIX
`;
  let sendWhole = (_: string) => {};
  const whole = new Promise<string>((resolve) => {
    sendWhole = resolve;
  });
  const { review, store, asked } = setUp({ review: async () => reviewData(big, [], true), whole: () => whole });
  await review.loadReview();
  // The first file and the next, from their parts; the whole patch is asked for after.
  expect(asked).toEqual(["steps", "parts 0,1", "patch"]);
  expect(store.get().cursor).toEqual({ side: "deletions", line: 2 });
  review.openFile(2);
  // Open at once, with nothing to draw until its part is in.
  expect(store.get().current).toBe(2);
  expect(store.get().files[2].hunks).toHaveLength(0);
  await wait();
  expect(asked.at(-1)).toBe("parts 2");
  expect(store.get().current).toBe(2);
  expect(store.get().cursor).toEqual({ side: "deletions", line: 6 });
  expect(store.get().files[2].hunks).toHaveLength(1);
  sendWhole(big);
  await wait();
  expect(store.get().files.map((f) => f.hunks.length)).toEqual([1, 1, 1]);
});

test("p from a big patch's first change goes round to the last file, though its part isn't in yet", async () => {
  const big = `${PATCH}diff --git a/c.ts b/c.ts
--- a/c.ts
+++ b/c.ts
@@ -5,2 +5,2 @@
 five
-six
+SIX
`;
  const { review, store } = setUp({
    review: async () => reviewData(big, [], true),
    whole: () => new Promise(() => {}),
  });
  await review.loadReview();
  expect(store.get().files[2].hunks).toHaveLength(0); // only its header so far
  review.jumpToChange(-1);
  await wait();
  expect(store.get().current).toBe(2);
  expect(store.get().cursor).toEqual({ side: "deletions", line: 6 });
});

test("a file still on its way doesn't open over the one you went to meanwhile", async () => {
  const big = `${PATCH}diff --git a/c.ts b/c.ts
--- a/c.ts
+++ b/c.ts
@@ -5,2 +5,2 @@
 five
-six
+SIX
`;
  const { review, store } = setUp({
    review: async () => reviewData(big, [], true),
    whole: () => new Promise(() => {}),
  });
  await review.loadReview();
  review.openFile(2); // its part is on its way
  review.openFile(0); // back, before it came
  await wait();
  expect(store.get().current).toBe(0);
});

test("the next change lets go of a comment, and opening a file leaves what an AI pass changed", async () => {
  const { review, store } = setUp({ review: async () => reviewData(PATCH, [draft("x", 1)]) });
  await review.loadReview();
  store.set({ focused: "x", cursor: { side: "additions", line: 1 } });
  review.jumpToChange(1);
  expect(store.get().focused).toBeNull();
  // j, the file list or the palette from there, the same file too.
  for (const index of [1, 1]) {
    store.set({ view: "agent" });
    review.openFile(index);
    expect(store.get().view).toBe("review");
    expect(store.get().current).toBe(index);
  }
});

test("a file with a hidden change stays at its hunks, shows whole with it, and folds back to hidden", async () => {
  const lines = (n: number) => Array.from({ length: n }, (_, i) => `l${i + 1}`);
  const before = [...lines(30), "call(a, b);", ...lines(30).map((l) => `t${l}`)];
  const after = ["L1", ...lines(30).slice(1), "call(", "  a,", "  b,", ");", ...lines(30).map((l) => `t${l}`)];
  // As nit sends it with line breaks hidden: the hunk of the reflowed call is cut.
  const patch = `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -1,4 +1,4 @@
-l1
+L1
 l2
 l3
 l4
`;
  const { review, store, queries } = setUp({ review: async () => reviewData(patch) });
  const contents = { old: `${before.join("\n")}\n`, new: `${after.join("\n")}\n` };
  queries.setQueryData(["file", hashText(patch), "a.ts", ""], contents);
  await review.loadReview();
  const file = () => store.get().files[0];
  await review.hydrateFile(0);
  // Its sides don't line up past the hunk: Pierre would throw drawing the rest.
  expect([file().isPartial, file().hunks.length]).toEqual([true, 1]);
  await review.showWholeFile("a.ts", true);
  expect([file().isPartial, file().hunks.length]).toEqual([false, 2]);
  expect(linesUp(file())).toBe(true);
  await review.showWholeFile("a.ts", false);
  expect([file().isPartial, file().hunks.length]).toEqual([true, 1]);
});

test("a file whose sides line up around its hunks is filled in from its text", async () => {
  const patch = `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -2,0 +3,1 @@
+new
@@ -5,1 +5,0 @@
-five
`;
  const { review, store, queries } = setUp({ review: async () => reviewData(patch) });
  queries.setQueryData(["file", hashText(patch), "a.ts", ""], {
    old: "one\ntwo\nthree\nfour\nfive\nsix\n",
    new: "one\ntwo\nnew\nthree\nfour\nsix\n",
  });
  await review.loadReview();
  await review.hydrateFile(0);
  expect([store.get().files[0].isPartial, linesUp(store.get().files[0])]).toEqual([false, true]);
});

test("a file clicked while a reload waits for the open one's part stays open", async () => {
  const big = (word: string) => `${PATCH}diff --git a/c.ts b/c.ts
--- a/c.ts
+++ b/c.ts
@@ -5,2 +5,2 @@
 five
-six
+${word}
`;
  let word = "SIX";
  const { review, store } = setUp({
    review: async () => reviewData(big(word), [], true),
    whole: () => new Promise(() => {}),
  });
  await review.loadReview();
  word = "SEVEN";
  const reload = review.loadReview({ quiet: true });
  await Promise.resolve();
  await Promise.resolve(); // the new list is in, and the open file's part is asked for
  review.openFile(2);
  await reload;
  await wait();
  expect(store.get().files[store.get().current].name).toBe("c.ts");
  expect(store.get().files[2].additionLines.join("")).toContain("SEVEN");
});

test("coming back to an unchanged review says which patch the page has, and keeps its files", async () => {
  const { review, store, asked } = setUp({ review: async () => reviewData(PATCH) });
  await review.loadReview();
  const { files, rev } = store.get();
  await review.loadReview({ quiet: true });
  expect(asked.at(-1)).toBe(`review have ${rev}`);
  expect(store.get().files).toEqual(files);
  expect(store.get().data?.files).toHaveLength(2);
});
