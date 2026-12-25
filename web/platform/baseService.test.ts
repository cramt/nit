import { expect, test } from "bun:test";
import { BaseService } from "./baseService";
import type { INotificationService } from "./notificationService";
import type { State } from "./state";
import { Store } from "./store";

function setUp(
  o: { suggesting?: boolean; save?: () => Promise<string[]>; change?: () => Promise<{ id: string }> } = {},
) {
  const did: string[] = [];
  const store = new Store({
    suggesting: o.suggesting ? { draftId: "d" } : null,
    data: { base: "origin/main" },
  } as unknown as Pick<State, "suggesting" | "data">);
  const notifications = {
    info: (t: string) => void did.push(`info ${t}`),
    error: (t: string) => void did.push(`error ${t}`),
  } as unknown as INotificationService;
  const service = new BaseService(
    store,
    { changeBase: o.change ?? (async (base) => ({ id: `on-${base}` })) },
    {
      finishEditing: () => void did.push("finish"),
      readyToPost:
        o.save ??
        (async () => {
          did.push("save");
          return [];
        }),
    },
    { moveSummary: (id) => void did.push(`summary ${id}`) },
    notifications,
    (id) => void did.push(`open ${id}`),
  );
  return { service, did };
}

test("what you were writing is saved and goes along before the other review opens", async () => {
  const { service, did } = setUp();
  await service.changeBase("HEAD");
  expect(did).toEqual(["finish", "save", "summary on-HEAD", "open on-HEAD"]);
});

test("the base it already has changes nothing", async () => {
  const { service, did } = setUp();
  await service.changeBase("origin/main");
  expect(did).toEqual([]);
});

test("you stay where you are when a comment can't be saved, the base isn't there, or a suggestion is open", async () => {
  const unsaved = setUp({ save: () => Promise.reject(new Error("x")) });
  await unsaved.service.changeBase("HEAD");
  expect(unsaved.did.at(-1)).toContain("couldn't save your comments");
  const missing = setUp({ change: () => Promise.reject(new Error("There's no branch or commit called x")) });
  await missing.service.changeBase("x");
  expect(missing.did.at(-1)).toBe("error There's no branch or commit called x");
  const suggesting = setUp({ suggesting: true });
  await suggesting.service.changeBase("HEAD");
  expect(suggesting.did).toEqual(["info Finish the suggestion first: ⌘↵ keeps it, Esc drops it."]);
  for (const { did } of [unsaved, missing, suggesting]) expect(did.some((d) => d.startsWith("open"))).toBe(false);
});

test("the base being changed to is said from the pick until the page leaves, and a second pick meanwhile is ignored", async () => {
  let answer = (_: { id: string }) => {};
  const { service, did } = setUp({
    change: () =>
      new Promise((resolve) => {
        answer = resolve;
      }),
  });
  let changes = 0;
  service.onDidChangeChanging(() => changes++);
  expect(service.changingTo).toBeNull();
  const first = service.changeBase("HEAD");
  expect(service.changingTo).toBe("HEAD");
  await service.changeBase("main");
  // The server is asked once what was being written is saved.
  await new Promise((resolve) => setTimeout(resolve, 0));
  answer({ id: "on-HEAD" });
  await first;
  expect(did.filter((d) => d.startsWith("open"))).toEqual(["open on-HEAD"]);
  expect(service.changingTo).toBe("HEAD");
  expect(changes).toBe(1);
});

test("a base that couldn't be changed to is no longer said, and can be picked again", async () => {
  const { service } = setUp({ change: () => Promise.reject(new Error("There's no branch or commit called x")) });
  await service.changeBase("x");
  expect(service.changingTo).toBeNull();
});
