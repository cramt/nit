import { expect, test } from "bun:test";
import { ClipboardService } from "./clipboardService";
import { NotificationService, type ToastManager } from "./notificationService";

function setUp(writeText: () => Promise<void>, isCommandCopied: boolean) {
  const toasts: string[] = [];
  const manager = { add: (t: { title: string }) => void toasts.push(t.title) } as unknown as ToastManager;
  const clipboard = new ClipboardService(new NotificationService(manager), {
    writeText,
    copyByCommand: () => isCommandCopied,
  });
  return { clipboard, toasts };
}

test("a copy says so; a refused one falls back to the older way, and says when that fails too", async () => {
  const first = setUp(async () => {}, false);
  first.clipboard.copy("x", "the path");
  const refused = async () => {
    throw new Error("no permission");
  };
  const second = setUp(refused, true);
  second.clipboard.copy("x", "the name");
  const third = setUp(refused, false);
  third.clipboard.copy("x", "the name");
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect([...first.toasts, ...second.toasts, ...third.toasts]).toEqual([
    "Copied the path",
    "Copied the name",
    "Couldn't copy to the clipboard.",
  ]);
});

test("a quiet write says nothing, and answers whether it copied", async () => {
  const refused = async () => {
    throw new Error("no permission");
  };
  const copied = setUp(async () => {}, false);
  const byCommand = setUp(refused, true);
  const failed = setUp(refused, false);
  expect(await copied.clipboard.write("x")).toBe(true);
  expect(await byCommand.clipboard.write("x")).toBe(true);
  expect(await failed.clipboard.write("x")).toBe(false);
  expect([...copied.toasts, ...byCommand.toasts, ...failed.toasts]).toEqual([]);
});
