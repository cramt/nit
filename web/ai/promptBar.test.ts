import { describe, expect, test } from "bun:test";
import { completed, completingAt, matching } from "./promptBar";

describe("the Ask composer's completions", () => {
  test("an @ word at the caret completes a changed file", () => {
    expect(completingAt("why does @upd", 13)).toEqual({ kind: "file", query: "upd", from: 9 });
  });

  test("an @ inside a word is not a mention", () => {
    expect(completingAt("mail me@home", 12)).toBeNull();
  });

  test("a leading slash completes a question; one later in the text does not", () => {
    expect(completingAt("/expl", 5)).toEqual({ kind: "command", query: "expl", from: 0 });
    expect(completingAt("and/or", 6)).toBeNull();
  });

  test("files whose name starts with the query come first", () => {
    expect(matching(["a/backupdata.md", "b/update.rs", "c/main.rs"], "upd")).toEqual([
      "b/update.rs",
      "a/backupdata.md",
    ]);
  });

  test("a pick replaces the word being completed and leaves the caret after it", () => {
    expect(completed("why does @upd fail", 13, 9, "web/update.ts")).toEqual({
      text: "why does web/update.ts  fail",
      caret: 23,
    });
  });
});
