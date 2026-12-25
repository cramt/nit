import { expect, test } from "bun:test";
import { keyOwner } from "./keyOwner";

test("a key's prefix says whose it is, and a prefix two providers share says nothing", () => {
  expect(keyOwner(" sk-ant-api03-abc ")).toBe("anthropic");
  expect(keyOwner("sk-proj-abc")).toBe("openai");
  expect(keyOwner("sk-svcacct-abc")).toBe("openai");
  expect(keyOwner("sk-or-v1-abc")).toBeNull();
  expect(keyOwner("sk-abc")).toBeNull();
});
