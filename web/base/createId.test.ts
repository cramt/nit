import { expect, test } from "bun:test";
import { createId } from "./createId";

test("ids are 21 URL-safe characters and don't repeat", () => {
  const ids = new Set(Array.from({ length: 1000 }, createId));
  expect(ids.size).toBe(1000);
  for (const id of ids) expect(id).toMatch(/^[A-Za-z0-9_-]{21}$/);
});
