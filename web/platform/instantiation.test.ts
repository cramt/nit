import { expect, test } from "bun:test";
import { toDisposable } from "../base/lifecycle";
import { createServiceId, ServiceCollection } from "./instantiation";

test("a collection gives back what was set, says when one is missing, and disposes newest first", () => {
  const first = createServiceId<{ name: string }>("first");
  const second = createServiceId<{ name: string }>("second");
  const services = new ServiceCollection();
  const disposed: string[] = [];
  services.set(first, { name: "a", ...toDisposable(() => disposed.push("a")) });
  services.set(second, { name: "b", ...toDisposable(() => disposed.push("b")) });
  expect(services.get(first).name).toBe("a");
  services.dispose();
  expect(disposed).toEqual(["b", "a"]);
  expect(() => services.get(first)).toThrow("No first");
});
