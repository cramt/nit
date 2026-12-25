import { expect, test } from "bun:test";
import type { Reply } from "../platform/types";
import { earlierOf } from "./earlier";

const say = (from: Reply["from"], at: number): Reply => ({ from, body: `${at}`, at });

test("a long thread folds to your comment and the last exchange", () => {
  const thread = [say("agent", 1), say("you", 2), say("agent", 3), say("you", 4), say("agent", 5)];
  expect(earlierOf(thread).map((r) => r.at)).toEqual([1, 2, 3]);
  // Your turn last: the answer it is to stays with it.
  expect(earlierOf(thread.slice(0, 4)).map((r) => r.at)).toEqual([1, 2]);
  // One message in between isn't worth a line in its place.
  expect(earlierOf(thread.slice(0, 3))).toEqual([]);
});
