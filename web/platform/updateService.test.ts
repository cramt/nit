import { expect, test } from "bun:test";
import { NotificationService, type ToastManager } from "./notificationService";
import {
  type AvailableUpdate,
  stepLabel,
  type UpdateEnvironment,
  UpdateService,
  type UpdateStatus,
  type Updating,
  type WhatsNew,
} from "./updateService";

function setUp(overrides: Partial<UpdateEnvironment> = {}, settingsOpen = false) {
  const toasts: { title: string; data?: { notes?: () => void } }[] = [];
  const manager = {
    add: (t: (typeof toasts)[number]) => {
      toasts.push(t);
      return "";
    },
  } as unknown as ToastManager;
  const state = {
    update: null as AvailableUpdate | null,
    updating: null as Updating | null,
    updateFailed: null as string | null,
    updateOpen: false,
    whatsNew: null as WhatsNew | null,
    settingsOpen,
  };
  let seen = 0;
  let told: string | null = null;
  let reloads = 0;
  let lastReloadMs = 0;
  let nowMs = 100_000;
  const environment: UpdateEnvironment = {
    readLastReloadMs: () => lastReloadMs,
    writeLastReloadMs: (ms) => {
      lastReloadMs = ms;
    },
    nowMs: () => nowMs,
    reload: () => void reloads++,
    postUpdate: async () => ({ ok: false, error: "No network" }),
    readTold: () => told,
    writeTold: (v) => {
      told = v;
    },
    getStatus: async () => null,
    postNotesSeen: async () => {
      seen++;
    },
    ...overrides,
  };
  const service = new UpdateService(
    new NotificationService(manager),
    { get: () => state, set: (patch) => void Object.assign(state, patch) },
    environment,
  );
  return {
    service,
    state,
    toasts,
    seen: () => seen,
    reloads: () => reloads,
    later: (ms: number) => {
      nowMs += ms;
    },
  };
}

const found = {
  type: "update" as const,
  current: "1.2.0",
  latest: "1.3.0",
  install: "binary" as const,
  auto: false,
};

test("a found update is kept for the badge, and nothing pops up over the page", () => {
  const { service, state, toasts } = setUp();
  service.handleUpdateFound(found);
  expect(state.update).toEqual({ current: "1.2.0", latest: "1.3.0", install: "binary", auto: false });
  expect(state.updateOpen).toBe(false);
  expect(toasts).toEqual([]);
});

test("an update that didn't start says why until the next try", async () => {
  const { service, state } = setUp();
  service.handleUpdateFound(found);
  await service.startUpdate();
  expect(state).toMatchObject({ updating: null, updateFailed: "No network", updateOpen: true });
  service.handleProgress({ type: "update-progress", stage: "start", done: 0, total: 0, since: 1 });
  expect(state.updateFailed).toBeNull();
});

test("one press is enough: a status read before the server took the update doesn't undo it", async () => {
  let answer = (_: { ok: boolean }) => {};
  const { service, state, later } = setUp({
    postUpdate: () =>
      new Promise((done) => {
        answer = done;
      }),
  });
  service.handleUpdateFound(found);
  const started = service.startUpdate();
  // The server is still asking GitHub: it says nothing runs, or the failure before this try.
  service.applyStatus(status(null));
  service.applyStatus(status({ state: "failed", reason: "No network" }));
  expect(state).toMatchObject({ updating: { stage: "start" }, updateFailed: null });
  answer({ ok: true });
  await started;
  // Asked for before the server's answer, and here after it.
  service.applyStatus(status(null));
  expect(state.updating?.stage).toBe("start");
  // From then on the server is believed.
  later(2_000);
  service.applyStatus(status({ state: "failed", reason: "Checksum" }));
  expect(state).toMatchObject({ updating: null, updateFailed: "Checksum" });
});

test("an update started in Settings is said there, not in the badge under it", async () => {
  const { service, state } = setUp({ postUpdate: async () => ({ ok: true }) }, true);
  service.handleUpdateFound(found);
  await service.startUpdate();
  expect(state).toMatchObject({ updateOpen: false, updating: { stage: "start" } });
});

test("nit built from source isn't updated: the badge opens on how to", async () => {
  let posts = 0;
  const { service, state } = setUp({
    postUpdate: async () => {
      posts++;
      return { ok: true };
    },
  });
  service.handleUpdateFound({ ...found, install: "source" });
  await service.startUpdate();
  expect(posts).toBe(0);
  expect(state).toMatchObject({ updateOpen: true, updating: null });
});

test("the page reloads once for a new build, not for the first hello or the same build, nor twice in a row", () => {
  const { service, reloads, later } = setUp();
  service.handleHello("a");
  service.handleHello("a");
  expect(reloads()).toBe(0);
  service.handleHello("b");
  expect(reloads()).toBe(1);
  later(5_000);
  service.handleHello("c");
  expect(reloads()).toBe(1);
  later(10_000);
  service.handleHello("c");
  expect(reloads()).toBe(2);
});

const status = (update: UpdateStatus["update"], latest: string | null = "1.3.0"): UpdateStatus => ({
  version: "1.2.0",
  build: "1.2.0+1",
  latest,
  install: "brew",
  auto: false,
  update,
});

test("a page that loads while nit updates shows the step, and stops when the server says it's over", () => {
  const { service, state } = setUp();
  service.applyStatus(status({ state: "running", stage: "brew", done: 0, total: 0, since: 5 }));
  expect(state.updating).toEqual({ stage: "brew", done: 0, total: 0, since: 5 });
  service.applyStatus(status(null, null));
  expect(state.updating).toBeNull();
});

test("a page with no live connection hears why an update failed, when it was showing it", () => {
  const { service, state } = setUp();
  service.applyStatus(status({ state: "running", stage: "brew", done: 0, total: 0, since: 5 }));
  service.applyStatus(status({ state: "failed", reason: "Homebrew couldn't upgrade nit" }));
  expect(state).toMatchObject({ updating: null, updateFailed: "Homebrew couldn't upgrade nit" });
  // A page that loads after it failed wasn't showing it: only the offer.
  const later = setUp();
  later.service.applyStatus(status({ state: "failed", reason: "Homebrew couldn't upgrade nit" }));
  expect(later.state).toMatchObject({ updateFailed: null, update: { latest: "1.3.0" } });
});

test("an updated nit says so once, however it was updated, and shows what changed since the one you had", () => {
  const { service, toasts, state, seen } = setUp();
  // Already shown, on this page or another: nothing to say.
  service.applyStatus(status({ state: "updated", to: "1.2.0" }, null));
  expect(toasts).toEqual([]);
  const updated = { ...status(null, null), notesFrom: "1.1.0" };
  service.applyStatus(updated);
  service.applyStatus(updated);
  expect(toasts.map((t) => t.title)).toEqual(["Updated to nit 1.2.0"]);
  expect(seen()).toBe(1);
  toasts[0].data?.notes?.();
  expect(state.whatsNew).toEqual({ from: "1.1.0", to: "1.2.0", upcoming: false });
});

test("a Homebrew update says which of its steps it is on", () => {
  const at = (stage: Updating["stage"]) => stepLabel({ stage, done: 0, total: 0 }, "1.2.0");
  expect([at("brew"), at("brew-download"), at("install"), at("restart")]).toEqual([
    "Upgrading with Homebrew…",
    "Homebrew is downloading nit 1.2.0…",
    "Installing nit 1.2.0…",
    "Restarting…",
  ]);
});

test("Update pressed before this page heard the offer asks the server, and starts the update", async () => {
  let posts = 0;
  const early = setUp({
    getStatus: async () => status(null),
    postUpdate: async () => {
      posts++;
      return { ok: true };
    },
  });
  await early.service.startUpdate();
  expect(posts).toBe(1);
  expect(early.state.update?.latest).toBe("1.3.0");
  expect(early.state.updating?.stage).toBe("start");

  const none = setUp({ getStatus: async () => status(null, null) });
  await none.service.startUpdate();
  expect(none.state.updateFailed).toBe("nit didn't find the newer release. Try again in a minute.");
});
