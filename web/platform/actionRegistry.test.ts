import { expect, test } from "bun:test";
import { type Action, ActionRegistry } from "./actionRegistry";

const action = (id: string): Action => ({ id, label: id, group: "View", keys: [], icon: null, run() {} });

test("registered actions are listed in order, a repeated id is refused, and disposing takes them away", () => {
  const registry = new ActionRegistry();
  let changes = 0;
  registry.onDidChange(() => changes++);
  const review = registry.registerActions([action("comment"), action("viewed")]);
  registry.registerActions([action("search")]);
  expect(registry.actions.map((a) => a.id)).toEqual(["comment", "viewed", "search"]);
  expect(() => registry.registerActions([action("search")])).toThrow('An action "search" is registered already.');
  review.dispose();
  expect(registry.actions.map((a) => a.id)).toEqual(["search"]);
  expect(changes).toBe(3);
});
