import { expect, test } from "bun:test";
import { diffLineKind } from "./CodeFrame";

test("a diff block's lines are added, removed, a hunk's header or context, as nit's diff colours them", () => {
  expect(diffLineKind("+const total = 1;")).toBe("add");
  expect(diffLineKind("-const total = 0;")).toBe("del");
  expect(diffLineKind("@@ -1,2 +1,2 @@")).toBe("hunk");
  expect(diffLineKind(" export default total;")).toBe("context");
  expect(diffLineKind("")).toBe("context");
});

test("a file header in a diff block is not an added or removed line", () => {
  expect(diffLineKind("+++ b/total.ts")).toBe("context");
  expect(diffLineKind("--- a/total.ts")).toBe("context");
});
