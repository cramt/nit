import { expect, test } from "bun:test";
import type { ConfigSetting } from "./api";
import { type KeybindingApi, KeybindingService } from "./keybindingService";

const comment = { id: "comment", keys: ["c"] };
const reload = { id: "reload", keys: ["r"] };
const reply = { id: "reply", keys: ["r"] };

function setUp(answer: (key: string, value: unknown) => Promise<unknown>, old: string | null = null) {
  const sent: [string, unknown][] = [];
  const api = {
    configListing: async () => ({ entries: [], problems: [] }),
    setConfig: async (key: string, value: unknown) => {
      sent.push([key, value]);
      return answer(key, value) as Promise<ConfigSetting>;
    },
  } as unknown as KeybindingApi;
  let cleared = false;
  const keybindings = new KeybindingService(
    api,
    { actions: [comment, reload, reply] },
    {
      read: () => old,
      clear: () => {
        cleared = true;
      },
    },
  );
  return { keybindings, sent, isCleared: () => cleared };
}

test("a binding set back to its default uses the action's own key again", async () => {
  const { keybindings, sent } = setUp(async (key, value) =>
    value ? { key, value, from: "user" } : { key, value: null },
  );
  await keybindings.setKeys("comment", ["h"]);
  expect(keybindings.getKeys(comment)).toEqual(["h"]);
  expect(keybindings.resolveBinding("c")).toBe("h");
  // A removed [keys] entry isn't listed any more, so nit answers it with a null value.
  await keybindings.setKeys("comment", null);
  expect(keybindings.getKeys(comment)).toEqual(["c"]);
  expect(sent.at(-1)).toEqual(["keys.comment", null]);
  // r is two actions' key: a hint written with it stays as written.
  expect(keybindings.resolveBinding("r")).toBe("r");
});

test("a refused binding keeps the keys before it and the reason; old keys move into the config once", async () => {
  const { keybindings, isCleared } = setUp(
    async () => {
      throw new Error("keys.comment: there's no such key");
    },
    JSON.stringify({ comment: ["x"] }),
  );
  await keybindings.loadBindings();
  expect(keybindings.getKeys(comment)).toEqual(["c"]);
  expect(keybindings.bindingErrors.comment).toBe("there's no such key");
  expect(isCleared()).toBe(true);
});

test("keys kept in the browser stay there when nit couldn't be reached, and go once it answers", async () => {
  const old = JSON.stringify({ comment: ["x"] });
  // The browser's error for a request that got no answer.
  const away = setUp(async () => Promise.reject(new TypeError("Failed to fetch")), old);
  await away.keybindings.loadBindings();
  expect(away.isCleared()).toBe(false);
  // Refused with nit's own words: that is an answer, so the old copy is done with.
  const refused = setUp(async () => Promise.reject(new Error('keys.comment: "x" isn\'t a key nit knows')), old);
  await refused.keybindings.loadBindings();
  expect(refused.isCleared()).toBe(true);
  expect(refused.keybindings.bindingErrors.comment).toContain("isn't a key");
});
