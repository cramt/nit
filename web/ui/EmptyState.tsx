import type { ReactNode } from "react";
import { Button } from "./Button";

/** Nothing to show in a whole pane. */
export function EmptyState({
  icon,
  title,
  body,
  actions,
}: {
  icon: ReactNode;
  title: string;
  body: string;
  /** The way on from here: a screen that says only what is wrong leaves the reader stuck. */
  actions?: ReactNode;
}) {
  return (
    <div className="grid h-full place-items-center bg-page px-4">
      <div className="flex max-w-sm flex-col items-center text-center">
        <span className="mb-3 flex size-9 items-center justify-center rounded-card bg-field text-ink-3 inset-ring inset-ring-line">
          {icon}
        </span>
        <p className="text-reading font-medium text-ink">{title}</p>
        <p className="mt-1 text-ink-3">{body}</p>
        {actions ? <div className="mt-4 flex flex-wrap items-center justify-center gap-2">{actions}</div> : null}
      </div>
    </div>
  );
}

/** Nothing to show in a list or a panel: one quiet line where the rows would be. */
export const EmptyLine = ({ children, className = "" }: { children: ReactNode; className?: string }) => (
  <p className={`px-2 py-2 text-caption text-ink-3 ${className}`}>{children}</p>
);

/** Every review nit has, from a screen that has none to show. */
export function AllReviews({ tone = "secondary" }: { tone?: "primary" | "secondary" | "ghost" }) {
  return (
    <Button tone={tone} onClick={() => window.location.assign("/")}>
      All reviews
    </Button>
  );
}

/** Loads this tab again: nit may be back, or the change made. */
export function Reload() {
  return (
    <Button tone="primary" onClick={() => window.location.reload()}>
      Reload
    </Button>
  );
}
