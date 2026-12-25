import { expect, test } from "bun:test";
import { afterLooking, barOf, isWriting, newAnswers, newsPaths } from "./agentNews";
import type { State } from "./state";
import type { CodeChange, Draft, Reply } from "./types";

const answer = (...paths: string[]): Reply => ({
  from: "agent",
  body: "Done.",
  at: 2,
  files: paths.map((path) => ({ status: "M", path })),
  after: "t2",
});
const you: Reply = { from: "you", body: "And the test?", at: 3 };
const draft = (id: string, ...replies: Reply[]) => ({ id, replies }) as Draft;

const edited = (agent?: string[]): CodeChange => ({
  commits: 0,
  forcePushed: false,
  baseMoved: false,
  files: true,
  seen: 1,
  agent,
});
const at = (patch: Partial<State>) =>
  ({ stale: null, desk: { listening: true, working: [] }, agentNews: null, drafts: [draft("a")], ...patch }) as State;

test("an answer is news when the page doesn't have it and it changed something", () => {
  const before = [draft("a", answer("pay.ts"), you), draft("b")];
  const after = [draft("a", answer("pay.ts"), you, answer("pay.ts", "pay.test.ts")), draft("b", answer())];
  expect(newAnswers(before, after)).toEqual([{ id: "a", at: 2, paths: ["pay.ts", "pay.test.ts"] }]);
  expect(newAnswers(after, after)).toEqual([]);
});

test("the news counts a file once, forgets a resolved comment's, and goes once looked at", () => {
  const news = {
    state: "in" as const,
    answers: [
      { id: "a", at: 0, paths: ["pay.ts"] },
      { id: "b", at: 0, paths: ["pay.ts", "types.ts"] },
    ],
  };
  expect(newsPaths({ agentNews: news, drafts: [draft("a"), draft("b")] })).toEqual(["pay.ts", "types.ts"]);
  expect(newsPaths({ agentNews: news, drafts: [draft("a")] })).toEqual(["pay.ts"]);
  expect(afterLooking(news, [{ id: "a", at: 0 }])?.answers.map((a) => a.id)).toEqual(["b"]);
  expect(
    afterLooking(news, [
      { id: "a", at: 0 },
      { id: "b", at: 0 },
    ]),
  ).toBeNull();
});

test("the bar is quiet while your agent works, and yours to refresh when the change is yours", () => {
  const working = { listening: true, working: ["a"] };
  const answers = [{ id: "a", at: 0, paths: ["pay.ts"] }];
  expect(barOf(at({}))).toBeNull();
  expect(barOf(at({ desk: working }))).toBeNull(); // nothing changed yet
  expect(barOf(at({ desk: working, stale: edited(["pay.ts"]) }))).toBe("working");
  expect(barOf(at({ desk: working, stale: edited([]) }))).toBe("stale"); // yours, from before it began
  expect(barOf(at({ stale: edited(["pay.ts"]) }))).toBe("stale"); // it stopped without an answer
  // Its answer: in, or waiting on you, or on its way with no Refresh flashing up.
  expect(barOf(at({ agentNews: { answers, state: "waiting" }, stale: edited(["pay.ts"]) }))).toBe("waiting");
  expect(barOf(at({ agentNews: { answers, state: "loading" }, stale: edited(["pay.ts"]) }))).toBe("changed");
  expect(barOf(at({ agentNews: { answers, state: "in" } }))).toBe("changed");
  expect(barOf(at({ agentNews: { answers, state: "in" }, stale: edited() }))).toBe("stale"); // you edited since
  expect(barOf(at({ agentNews: { answers, state: "in" }, drafts: [] }))).toBeNull(); // resolved
});

test("a comment, a suggestion, an answer and a question are all writing", () => {
  const idle = { editing: null, answering: null, suggesting: null, asking: null };
  expect(isWriting(idle)).toBe(false);
  expect(isWriting({ ...idle, editing: "a" })).toBe(true);
  expect(isWriting({ ...idle, answering: "a" })).toBe(true);
  expect(isWriting({ ...idle, asking: { path: "pay.ts", side: "additions", start: 1, end: 1 } })).toBe(true);
});
