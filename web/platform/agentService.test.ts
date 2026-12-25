import { expect, test } from "bun:test";
import type { ILicenseService } from "./licenseService";
import { NotificationService, type ToastManager } from "./notificationService";
import type { State } from "./state";
import { Store } from "./store";
import type { AgentRun, Draft } from "./types";

// The service reaches api.ts (through its refusal helper), which reads the page's address as it loads.
Object.assign(globalThis, { location: { pathname: "/" }, matchMedia: () => ({ matches: false }) });
const { AgentService } = await import("./agentService");
Reflect.deleteProperty(globalThis, "matchMedia");

const run = (patch: Partial<AgentRun>): AgentRun =>
  ({ id: "r1", state: "running", error: null, drafts: ["a", "b"], outcomes: [], files: [], ...patch }) as AgentRun;

const IDLE = { editing: null, answering: null, suggesting: null, asking: null, agentNews: null };

function setUp(stopAgent: () => Promise<unknown> = async () => ({ ok: true })) {
  const toasts: string[] = [];
  const manager = { add: (t: { title: string }) => void toasts.push(t.title) } as unknown as ToastManager;
  const store = new Store<State>({ agent: null, agentActivity: [] } as unknown as State);
  const calls: string[] = [];
  const api = {
    stopAgent,
    applyAgent: async (ids?: string[]) => {
      calls.push(`apply ${ids?.join(",")}`);
      return { run: run({ drafts: ids ?? [] }) };
    },
  };
  const agent = new AgentService(
    store,
    api as never,
    new NotificationService(manager),
    { loadReview: async () => void calls.push("reload"), refreshFromCode: async () => void calls.push("bring in") },
    {} as ILicenseService,
    { readyToPost: async () => ["a", "b"] },
  );
  return { agent, store, calls, toasts };
}

test("a pass applies the comments on screen, or the ones it is given", async () => {
  const { agent, calls } = setUp();
  await agent.apply();
  await agent.apply(["b"]);
  expect(calls).toEqual(["apply a,b", "apply b"]);
});

test("a pass that ends reads the review again and says what it did", async () => {
  const { agent, calls, toasts } = setUp();
  agent.handleEvent({ type: "run", run: run({}) });
  agent.handleEvent({
    type: "run",
    run: run({
      state: "done",
      outcomes: [{ status: "done" }] as AgentRun["outcomes"],
      files: [{ status: "modified", path: "x.ts" }],
    }),
  });
  await Promise.resolve();
  await Promise.resolve();
  expect(calls).toEqual(["reload"]);
  expect(toasts).toEqual(["AI applied 1 of 2 comments · 1 file changed"]);
});

test("the agent's live activity keeps its last 300 lines", () => {
  const { agent, store } = setUp();
  for (let i = 0; i < 305; i++) agent.handleEvent({ type: "text", text: String(i) });
  expect(store.get().agentActivity.length).toBe(300);
});

test("a pass the live stream ended before its request answered stays ended", async () => {
  const { agent, store } = setUp();
  const started = agent.apply(["a"]);
  agent.handleEvent({ type: "run", run: run({ drafts: ["a"] }) });
  agent.handleEvent({ type: "run", run: run({ drafts: ["a"], state: "failed", error: "boom" }) });
  await started;
  expect(store.get().agent?.state).toBe("failed");
});

test("a stop is said until what it stopped has ended, and a second press sends nothing more", async () => {
  let stops = 0;
  const { agent, store } = setUp(async () => ({ ok: !!++stops }));
  let changes = 0;
  agent.onDidChangeStopping(() => changes++);
  agent.handleEvent({ type: "run", run: run({}) });
  await agent.stop();
  await agent.stop();
  expect([agent.stopping, stops, changes]).toEqual(["r1", 1, 1]);
  // A job is stopped the same way; the pass that ended no longer counts as being stopped.
  store.set({ agent: run({ state: "stopped" }), job: { id: "j1", state: "running" } } as Partial<State>);
  await agent.stop();
  expect([agent.stopping, stops]).toEqual(["j1", 2]);
});

test("a stop nit's server refuses is said, and the Stop button is back", async () => {
  const { agent, toasts } = setUp(async () => {
    throw new Error("unreachable");
  });
  agent.handleEvent({ type: "run", run: run({}) });
  await agent.stop();
  expect(agent.stopping).toBeNull();
  expect(toasts).toEqual(["Couldn't stop AI. It is still working."]);
});

test("with nothing running, Stop asks nothing", async () => {
  let stops = 0;
  const { agent } = setUp(async () => ({ ok: !!++stops }));
  await agent.stop();
  expect([agent.stopping, stops]).toEqual([null, 0]);
});

const answered = (id: string, ...paths: string[]) =>
  ({
    id,
    replies: [
      { from: "agent", body: "Done.", at: 1, after: "t1", files: paths.map((path) => ({ status: "M", path })) },
    ],
  }) as Draft;

test("your agent's answer brings its changes in at once, and Show opens every one you haven't seen", async () => {
  const { agent, store, calls } = setUp();
  store.set({ ...IDLE, drafts: [{ id: "a" }, { id: "b" }] as Draft[] });
  agent.handleEvent({ type: "drafts", drafts: [answered("a", "pay.ts")] });
  store.set({ drafts: [answered("a", "pay.ts"), { id: "b" } as Draft] });
  await Promise.resolve();
  expect(calls).toEqual(["bring in"]);
  expect(store.get().agentNews?.state).toBe("in");
  // A question back changes nothing, so nothing comes in.
  agent.handleEvent({ type: "drafts", drafts: [answered("b")] });
  expect(calls).toEqual(["bring in"]);
  agent.showAnswers();
  expect(store.get()).toMatchObject({ view: "agent", changesOf: [{ id: "a", at: 0 }], agentNews: null });
  agent.dispose();
});

test("while you write, your agent's changes wait until you're done", async () => {
  const { agent, store, calls } = setUp();
  store.set({ ...IDLE, drafts: [{ id: "a" }, { id: "b" }] as Draft[], editing: "b" });
  agent.handleEvent({ type: "drafts", drafts: [answered("a", "pay.ts")] });
  expect(calls).toEqual([]);
  expect(store.get().agentNews?.state).toBe("waiting");
  store.set({ editing: null });
  expect(calls).toEqual(["bring in"]);
  await Promise.resolve();
  expect(store.get().agentNews?.state).toBe("in");
  agent.dispose();
});
