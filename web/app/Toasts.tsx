import { Toast } from "@base-ui/react/toast";
import type { ReactNode } from "react";
import type { ToastLook } from "../platform/notificationService";
import { ArrowUpCircle, Check, WarningCircle, Xmark } from "../ui/icons";
import { Kbd } from "../ui/Kbd";

/** The mark at a toast's start: its kind, at a glance. */
function mark({ kind }: ToastLook): ReactNode {
  if (kind === "error") return <WarningCircle className="text-red" />;
  if (kind === "question") return <ArrowUpCircle className="text-accent-ink" />;
  // Done is the usual case: it needs no colour to be read.
  return <Check className="text-ink-3" />;
}

const ACTION =
  "flex h-6 shrink-0 items-center rounded-control px-2 text-caption font-medium transition active:scale-97 outline-none focus-visible:shadow-focus-field";

/** A toast's buttons: What's new for release notes, then its action. */
function buttons(look: ToastLook, action: unknown): ReactNode {
  return (
    <>
      {look.notes ? (
        <button type="button" onClick={look.notes} className={`${ACTION} text-ink-2 hover:bg-hover hover:text-ink`}>
          What's new
        </button>
      ) : null}
      {action ? (
        <Toast.Action
          className={`${ACTION} ${
            look.kind === "question"
              ? "bg-accent-solid text-on-accent shadow-solid hover:bg-accent-solid-hover"
              : look.kind === "undo"
                ? "text-ink-2 hover:bg-hover hover:text-ink"
                : "bg-field text-ink inset-ring inset-ring-line hover:bg-hover"
          }`}
        />
      ) : null}
    </>
  );
}

/**
 * The page's toasts: one card at the bottom centre, over the code rather
 * than any control; the newest in front, the ones before it tucked behind, fanned out while the
 * pointer or focus is on them. Hovering pauses their timers; Esc dismisses the one focused;
 * F6 reaches them from the keyboard (Base UI). The stack's geometry and motion are in overlays.css.
 */
export function Toasts() {
  const { toasts: list, close } = Toast.useToastManager();
  return (
    <Toast.Portal>
      <Toast.Viewport
        className="toast-viewport"
        // F6 brings focus to the stack: Esc there dismisses the newest; on a toast, that toast.
        onKeyDown={(e) => {
          if (e.key !== "Escape" || !list[0]) return;
          e.stopPropagation();
          close(list[0].id);
        }}
      >
        {list.map((t) => {
          const look = (t.data ?? {}) as ToastLook;
          return (
            <Toast.Root
              key={t.id}
              toast={t}
              swipeDirection="down"
              className="toast group/toast rounded-card bg-overlay text-body text-ink shadow-pop"
              onKeyDown={(e) => {
                if (e.key !== "Escape") return;
                e.stopPropagation();
                close(t.id);
              }}
            >
              <div className="toast-body flex items-start gap-2.5 py-2 pr-2 pl-3">
                <span className="flex h-6 shrink-0 items-center [&_svg]:size-4">{mark(look)}</span>
                <div className="min-w-0 flex-1 py-0.5">
                  <Toast.Title className={`text-pretty ${look.kind === "error" ? "line-clamp-4" : "line-clamp-2"}`} />
                  {t.description ? <Toast.Description className="mt-0.5 text-caption text-ink-2" /> : null}
                </div>
                {buttons(look, t.actionProps)}
                {look.kind === "undo" ? <Kbd k="Mod+z" quiet /> : null}
                {/* One that stays has its × in the row; one that goes shows it at the corner, only
                    while it is under the pointer or has focus, so the row keeps its room. */}
                <Toast.Close
                  aria-label="Dismiss"
                  className={
                    look.kind === "question"
                      ? "flex size-6 shrink-0 items-center justify-center rounded-control text-ink-3 transition hover:bg-hover hover:text-ink"
                      : "absolute -top-2 -left-2 flex size-5 items-center justify-center rounded-full bg-overlay text-ink-3 opacity-0 shadow-pop transition hover:text-ink focus-visible:opacity-100 group-hover/toast:opacity-100 group-focus-within/toast:opacity-100"
                  }
                >
                  <Xmark width={12} height={12} />
                </Toast.Close>
              </div>
            </Toast.Root>
          );
        })}
      </Toast.Viewport>
    </Toast.Portal>
  );
}
