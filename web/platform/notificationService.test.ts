import { expect, test } from "bun:test";
import { NotificationService, type ToastManager } from "./notificationService";

type Added = { id: string; title: string; timeout?: number; data?: unknown; actionProps?: { onClick?: () => void } };

function fakeToastManager() {
  const added: Added[] = [];
  const closed: string[] = [];
  const manager = {
    add: (toast: Omit<Added, "id">) => {
      const id = `toast-${added.length + 1}`;
      added.push({ ...toast, id });
      return id;
    },
    close: (id: string) => void closed.push(id),
  } as unknown as ToastManager;
  return { manager, added, closed };
}

test("an undoable toast can be undone once, from the toast or after it, and closes when undone", () => {
  const { manager, added, closed } = fakeToastManager();
  const notifications = new NotificationService(manager);
  let undone = 0;
  expect(notifications.canUndo).toBe(false);
  notifications.info("Comment deleted", () => undone++);
  expect(notifications.canUndo).toBe(true);
  notifications.undoLast();
  notifications.undoLast();
  expect(undone).toBe(1);
  expect(closed).toEqual(["toast-1"]);
  expect(notifications.canUndo).toBe(false);
  expect(added[0]).toMatchObject({ title: "Comment deleted", timeout: 4000, data: { kind: "undo" } });
});

test("an error stays longer and is marked; a notice carries its button", () => {
  const { manager, added } = fakeToastManager();
  const notifications = new NotificationService(manager);
  let opened = false;
  notifications.error("nit isn't running");
  notifications.notify("Review posted", {
    label: "Open",
    run: () => {
      opened = true;
    },
  });
  expect(added[0]).toMatchObject({ timeout: 8000, data: { kind: "error" } });
  added[1].actionProps?.onClick?.();
  expect(added[1]).toMatchObject({ timeout: 6000 });
  expect(opened).toBe(true);
});
