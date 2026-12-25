import { Toast } from "@base-ui/react/toast";
import { createServiceId } from "./instantiation";

/**
 * What a toast says about itself, in its `data` (`notificationService.ts`, `updateService.ts`,
 * `loginOfferService.ts`). Its kind, one of:
 * - `done` (the default): something happened; its button, if any, is a way on.
 * - `undo`: something happened, and its button undoes it, as ⌘Z does.
 * - `error`: something went wrong; drawn red, announced at once, kept longer.
 * - `question`: asks; it stays until answered, its button the thing to do, drawn filled.
 *
 * `notes` shows the release notes of the update just installed.
 */
export type ToastLook = {
  kind?: "done" | "undo" | "error" | "question";
  notes?: () => void;
};

export type ToastManager = ReturnType<typeof Toast.createToastManager>;

const INFO_TIMEOUT_MS = 4000;
const NOTICE_TIMEOUT_MS = 6000;
const ERROR_TIMEOUT_MS = 8000;

/** What the page tells you in a toast, and the one action you can still undo. */
export interface INotificationService {
  /**
   * Base UI's manager of the page's toasts: the toast stack reads it, and a service that keeps one
   * toast up and changes it in place (an update's progress) uses it directly.
   */
  readonly toastManager: ToastManager;
  /** Says something was done. With `undo`, the toast offers it, and ⌘Z runs it after the toast has gone. */
  info(message: string, undo?: () => void): void;
  /** A toast with a button ("Open" after posting a review). */
  notify(message: string, action?: { label: string; run: () => void }): void;
  /** Something went wrong: shown longer, with a warning mark, wrapped instead of cut off. */
  error(message: string): void;
  readonly canUndo: boolean;
  /** Runs the last undoable action and closes its toast. */
  undoLast(): void;
}

export const INotificationService = createServiceId<INotificationService>("notificationService");

export class NotificationService implements INotificationService {
  private _lastUndo: (() => void) | null = null;
  private _lastUndoToastId: string | null = null;

  constructor(readonly toastManager: ToastManager = Toast.createToastManager()) {}

  get canUndo() {
    return this._lastUndo !== null;
  }

  info(message: string, undo?: () => void) {
    if (undo) this._lastUndo = undo;
    const id = this.toastManager.add({
      title: message,
      timeout: INFO_TIMEOUT_MS,
      actionProps: undo ? { children: "Undo", onClick: () => this.undoLast() } : undefined,
      data: { kind: undo ? "undo" : "done" } satisfies ToastLook,
    });
    if (undo) this._lastUndoToastId = id;
  }

  notify(message: string, action?: { label: string; run: () => void }) {
    this.toastManager.add({
      title: message,
      timeout: NOTICE_TIMEOUT_MS,
      actionProps: action ? { children: action.label, onClick: action.run } : undefined,
    });
  }

  error(message: string) {
    // Read out at once, not after what's being said now (Base UI's assertive region).
    this.toastManager.add({
      title: message,
      timeout: ERROR_TIMEOUT_MS,
      priority: "high",
      data: { kind: "error" } satisfies ToastLook,
    });
  }

  undoLast() {
    const undo = this._lastUndo;
    this._lastUndo = null;
    if (this._lastUndoToastId) this.toastManager.close(this._lastUndoToastId);
    this._lastUndoToastId = null;
    undo?.();
  }
}
