import type { ReactNode } from "react";
import { Button } from "./Button";

/**
 * One thing nit needs from you, why, the one action that gives it, and a
 * way to put it off. Everything else waits behind it.
 */
export function OneAsk({
  title,
  children,
  action,
  onLater,
  bare = false,
}: {
  title: ReactNode;
  /** Why it's needed: a sentence. */
  children: ReactNode;
  /** The one action, a primary button. */
  action: ReactNode;
  /** "Not now": left out when the ask can't be put off. */
  onLater?: () => void;
  /** Inside another card: no card of its own. */
  bare?: boolean;
}) {
  return (
    <section className={bare ? "" : "rounded-card bg-inset px-3.5 py-3 ring ring-line"}>
      <h3 className="text-body font-medium text-ink">{title}</h3>
      <p className="mt-1 text-caption text-pretty text-ink-2">{children}</p>
      <div className="mt-3 flex items-center gap-1.5">
        {action}
        {onLater ? (
          <Button tone="ghost" size="sm" onClick={onLater}>
            Not now
          </Button>
        ) : null}
      </div>
    </section>
  );
}

const STRIP = {
  red: "bg-red-tint text-red-ink",
  orange: "bg-orange-tint text-orange-ink",
  quiet: "bg-field text-ink-2",
} as const;

/**
 * Something that ended without its result (failed, stopped, out of
 * date) says so in a strip on top, and the card under it keeps what it was with one way forward.
 */
export function Lapsed({
  status,
  tone,
  reason,
  children,
  action,
}: {
  /** One word: Failed, Stopped, Outdated. */
  status: string;
  tone: keyof typeof STRIP;
  reason?: ReactNode;
  /** What it was, and when. */
  children: ReactNode;
  /** The one way forward. */
  action?: ReactNode;
}) {
  return (
    <div className="overflow-hidden rounded-card ring ring-line">
      <p className={`flex min-h-7 items-baseline gap-1.5 px-2.5 py-1.5 text-caption ${STRIP[tone]}`}>
        <span className="shrink-0 font-medium">{status}</span>
        {reason ? <span className="min-w-0 text-pretty text-ink-2">{reason}</span> : null}
      </p>
      <div className="flex min-h-8 items-center gap-2 bg-inset px-2.5 py-1 text-caption text-ink-3 tabular-nums shadow-hairline-t">
        <div className="min-w-0 flex-1 truncate">{children}</div>
        {action}
      </div>
    </div>
  );
}
