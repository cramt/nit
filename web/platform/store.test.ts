import { expect, test } from "bun:test";
import { Store } from "./store";

test("a patch merges into the state, and listeners hear it at once, until they stop", () => {
  const store = new Store({ count: 0, name: "a" });
  const heard: number[] = [];
  const subscription = store.onDidChange(() => heard.push(store.get().count));
  store.set({ count: 1 });
  store.set((s) => ({ count: s.count + 1 }));
  expect(store.get()).toEqual({ count: 2, name: "a" });
  expect(heard).toEqual([1, 2]);
  subscription.dispose();
  store.set({ count: 3 });
  expect(heard).toEqual([1, 2]);
});
