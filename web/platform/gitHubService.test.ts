import { expect, test } from "bun:test";
import { type GitHubApi, GitHubService, type GitHubSlice } from "./gitHubService";
import { LicenseService, type LicenseSlice } from "./licenseService";
import { NotificationService, type ToastManager } from "./notificationService";
import { Store } from "./store";
import type { GitHubState, Thread } from "./types";

const thread = (id: string, resolved = false) =>
  ({ id, resolved, comments: [{ id: `${id}-c1`, author: "ana" }] }) as unknown as Thread;
const ready = (threads: Thread[]) => ({ status: "ready", viewer: "me", threads }) as unknown as GitHubState;

function setUp(resolve: () => Promise<unknown>, github = async () => ready([])) {
  const toasts: string[] = [];
  const manager = { add: (t: { title: string }) => void toasts.push(t.title) } as unknown as ToastManager;
  const store = new Store<GitHubSlice>({ github: ready([thread("t1")]), freshComments: new Set() });
  const api = {
    github,
    resolveThread: resolve,
  } as unknown as GitHubApi;
  return { gitHub: new GitHubService(store, api, new NotificationService(manager)), store, toasts };
}

const resolvedOf = (store: Store<GitHubSlice>) => {
  const github = store.get().github;
  return github?.status === "ready" ? github.threads[0].resolved : null;
};

test("resolving shows at once and goes back, with the reason, when GitHub refuses", async () => {
  const { gitHub, store, toasts } = setUp(async () => {
    throw new Error("not allowed");
  });
  const resolving = gitHub.setThreadResolved("t1", true);
  expect(resolvedOf(store)).toBe(true);
  await resolving;
  expect(resolvedOf(store)).toBe(false);
  expect(toasts).toEqual(["not allowed"]);
});

test("a load answered after a resolve or a newer load is dropped", async () => {
  const answers: PromiseWithResolvers<GitHubState>[] = [];
  const { gitHub, store } = setUp(
    async () => ({}),
    () => {
      answers.push(Promise.withResolvers<GitHubState>());
      return answers[answers.length - 1].promise;
    },
  );
  const first = gitHub.loadPullRequest();
  await gitHub.setThreadResolved("t1", true);
  answers[0].resolve(ready([thread("t1")]));
  await first;
  expect(resolvedOf(store)).toBe(true);
  const older = gitHub.loadPullRequest();
  const newer = gitHub.loadPullRequest();
  answers[2].resolve(ready([thread("t1", true)]));
  answers[1].resolve(ready([thread("t1")]));
  await Promise.all([older, newer]);
  expect(resolvedOf(store)).toBe(true);
});

test("Try again answers whether nit could ask, and a failure leaves the screen as it was", async () => {
  let reachable = false;
  const unavailable = { status: "unavailable", reason: "GitHub didn't answer." } as GitHubState;
  const { gitHub, store } = setUp(
    async () => ({}),
    async () => {
      if (!reachable) throw new Error("Failed to fetch");
      return unavailable;
    },
  );
  expect(await gitHub.checkPullRequest()).toBe(false);
  expect(store.get().github?.status).toBe("ready");
  reachable = true;
  expect(await gitHub.checkPullRequest()).toBe(true);
  expect(store.get().github).toEqual(unavailable);
});

test("a comment pushed while the page is open is new until its thread is looked at", () => {
  const { gitHub, store } = setUp(async () => ({}));
  gitHub.applyLiveUpdate(
    ready([{ ...thread("t1"), comments: [...thread("t1").comments, { id: "c2", author: "bo" }] } as Thread]),
  );
  expect([...store.get().freshComments]).toEqual(["c2"]);
  gitHub.markThreadSeen("t1");
  expect(store.get().freshComments.size).toBe(0);
});

test("Community locks AI features until the server says otherwise, and Pro opens at its section", async () => {
  const store = new Store<LicenseSlice>({ license: null, settingsOpen: false, settingsSection: "appearance" });
  const license = new LicenseService(store, async () => ({ edition: { edition: "community" } }) as never);
  expect(license.isAiLocked).toBe(false);
  await license.loadLicense();
  expect(license.isAiLocked).toBe(true);
  license.openProSettings();
  expect(store.get()).toMatchObject({ settingsOpen: true, settingsSection: "license" });
});
