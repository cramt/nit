import { Popover } from "@base-ui/react/popover";
import { type ReactNode, useEffect, useState } from "react";
import { disposableInterval } from "../base/async";
import { setState, useStore } from "../platform/state";
import { IUpdateService, installsItself, stepLabel } from "../platform/updateService";
import { useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { ArrowUpCircle, WarningCircle } from "../ui/icons";
import { POPUP } from "../ui/Menu";
import { Spinner } from "../ui/Spinner";
import { Tooltip } from "../ui/Tooltip";

/** How long an update has run, in a word or two. */
function running(sinceMs: number, nowMs: number) {
  const seconds = Math.max(0, Math.round((nowMs - sinceMs) / 1000));
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
}

/**
 * A newer nit is out, nit is updating itself, or an update failed: a badge in the page's own bar,
 * so it covers nothing, there until nit is updated. Pressed, it says more and has the buttons; an
 * update started there, or in the palette, goes on in the same place.
 */
export function UpdateBadge() {
  const update = useStore((s) => s.update);
  const updating = useStore((s) => s.updating);
  const failed = useStore((s) => s.updateFailed);
  const open = useStore((s) => s.updateOpen);
  if (!update && !updating && !failed) return null;
  const latest = update?.latest ?? "";
  const label = updating
    ? stepLabel(updating, latest).replace(/…$/, "")
    : failed
      ? "nit didn't update"
      : `nit ${latest} is out`;
  return (
    <Popover.Root open={open} onOpenChange={(updateOpen) => setState({ updateOpen })}>
      <Tooltip label={label}>
        <Popover.Trigger
          className={`flex h-5 shrink-0 items-center gap-1 rounded-chip px-1.5 text-micro font-medium outline-none transition-colors focus-visible:shadow-focus-field ${
            failed && !updating
              ? "bg-red-tint text-red-ink hover:bg-red-tint/80"
              : "bg-accent-tint text-accent-ink hover:bg-accent-tint/80"
          }`}
        >
          {updating ? (
            <Spinner className="size-3" />
          ) : failed ? (
            <WarningCircle width={12} height={12} />
          ) : (
            <ArrowUpCircle width={12} height={12} />
          )}
          {updating ? "Updating" : "Update"}
        </Popover.Trigger>
      </Tooltip>
      <Popover.Portal>
        <Popover.Positioner side="bottom" align="end" sideOffset={6} collisionPadding={8} className="z-50">
          <Popover.Popup className={`w-[min(300px,calc(100vw-16px))] p-3 ${POPUP}`}>
            {updating ? <Progress /> : failed ? <Failed reason={failed} /> : <Offer />}
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}

function Offer() {
  const update = useStore((s) => s.update);
  const updates = useService(IUpdateService);
  if (!update) return null;
  const { current, latest, install } = update;
  return (
    <>
      <Title>nit {latest} is out</Title>
      <Detail>
        {install === "source"
          ? "This nit is built from source: git pull, then mise build."
          : installsItself(update)
            ? "It installs itself when no AI job is running."
            : `You have ${current}.`}
      </Detail>
      <div className="mt-3 flex justify-end gap-1.5">
        <Button
          tone="ghost"
          onClick={() => {
            setState({ updateOpen: false });
            updates.showNotes(current, latest, true);
          }}
        >
          What's new
        </Button>
        {install === "source" ? null : (
          <Button tone="primary" onClick={() => updates.startUpdate()}>
            Update and restart
          </Button>
        )}
      </div>
    </>
  );
}

function Progress() {
  const updating = useStore((s) => s.updating);
  const latest = useStore((s) => s.update?.latest ?? "");
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const tick = disposableInterval(() => setNow(Date.now()), 1000);
    return () => tick.dispose();
  }, []);
  if (!updating) return null;
  const { stage, done, total, since } = updating;
  return (
    <>
      <div className="flex items-baseline justify-between gap-3">
        <Title>{stepLabel(updating, latest)}</Title>
        <span className="shrink-0 text-caption text-ink-3 tabular-nums">{running(since, now)}</span>
      </div>
      {stage === "download" && total ? (
        <span aria-hidden className="mt-2.5 mb-2 block h-1 overflow-hidden rounded-full bg-field">
          <span
            className="block h-full origin-left rounded-full bg-accent transition"
            style={{ scale: `${Math.min(1, done / total)} 1` }}
          />
        </span>
      ) : null}
      <Detail>This page reloads when it's done.</Detail>
    </>
  );
}

function Failed({ reason }: { reason: string }) {
  const updates = useService(IUpdateService);
  return (
    <>
      <Title>nit didn't update</Title>
      <Detail>{reason}</Detail>
      <div className="mt-3 flex justify-end">
        <Button onClick={() => updates.startUpdate()}>Try again</Button>
      </div>
    </>
  );
}

const Title = ({ children }: { children: ReactNode }) => (
  <Popover.Title className="min-w-0 text-body font-medium text-ink tabular-nums">{children}</Popover.Title>
);
const Detail = ({ children }: { children: ReactNode }) => (
  <Popover.Description className="mt-0.5 text-caption text-pretty wrap-anywhere text-ink-2">
    {children}
  </Popover.Description>
);
