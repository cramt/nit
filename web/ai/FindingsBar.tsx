import { Popover } from "@base-ui/react/popover";
import { useState } from "react";
import { titleOf } from "../conversation/review";
import { IDraftsService, isWaiting, orderFindings } from "../platform/draftsService";
import { IJobService } from "../platform/jobService";
import { useStore, useStoreList } from "../platform/state";
import type { Draft } from "../platform/types";
import { useService } from "../platform/useService";
import { Button, ButtonKey } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { IconButton } from "../ui/IconButton";
import { Check, NavArrowDown, NavArrowUp, Sparks } from "../ui/icons";
import { POPUP } from "../ui/Menu";
import { basename } from "../ui/paths";
import { Tooltip } from "../ui/Tooltip";

const plural = (n: number, one: string) => `${n} ${n === 1 ? one : `${one}s`}`;

/**
 * The co-review's findings, gone through in the code: a slim bar under the file's header while
 * any waits for your answer. It says how many are left and names the one you are on, steps to
 * the next (what matters most first) and answers it. The code stays in view the whole way: there
 * is no report to read apart from it.
 */
export function FindingsBar() {
  const draftsService = useService(IDraftsService);
  const jobs = useService(IJobService);
  const drafts = useStoreList((s) => s.drafts.filter(isWaiting));
  const files = useStore((s) => s.files);
  const focused = useStore((s) => s.focused);
  const waiting = orderFindings({ drafts, files });
  if (!waiting.length) return null;
  const at = waiting.findIndex((d) => d.id === focused);
  const current = waiting[at];
  const important = waiting.filter((d) => d.proposal?.severity === "important").length;
  return (
    <section
      aria-label="Co-review findings"
      className="flex h-9 shrink-0 items-center gap-2 bg-accent-tint/40 px-3 text-caption shadow-hairline-b @2xl/pane:px-4"
    >
      <Sparks width={14} height={14} className="shrink-0 text-accent-ink" aria-hidden />
      {current?.proposal ? (
        <>
          <span className="shrink-0 font-medium text-ink tabular-nums">
            Finding {at + 1} of {waiting.length}
          </span>
          {current.proposal.severity === "important" ? <Chip tone="red">Important</Chip> : null}
          {current.proposal.verdict === "PLAUSIBLE" ? (
            <Tooltip label="Rests on one thing AI couldn't verify">
              <Chip>Unverified</Chip>
            </Tooltip>
          ) : null}
          <span className="min-w-0 flex-1 truncate text-ink-2 @max-xl/pane:hidden">{titleOf(current.body)}</span>
          <span className="ml-auto flex shrink-0 items-center gap-1">
            <IconButton
              label="Previous finding"
              keys="Shift+["
              size="sm"
              onClick={() => draftsService.focusAdjacentFinding(-1)}
            >
              <NavArrowUp />
            </IconButton>
            <IconButton
              label="Next finding"
              keys="Shift+]"
              size="sm"
              onClick={() => draftsService.focusAdjacentFinding(1)}
            >
              <NavArrowDown />
            </IconButton>
            <Tooltip label="Dismiss: it stays here, folded" keys="Backspace">
              <Button tone="ghost" size="sm" onClick={() => draftsService.dismissFinding(current.id)}>
                Dismiss
              </Button>
            </Tooltip>
            <Tooltip label="Make it your comment" keys="y">
              <Button tone="primary" size="sm" onClick={() => jobs.accept(current.id)}>
                Accept
              </Button>
            </Tooltip>
          </span>
        </>
      ) : (
        <>
          <span className="shrink-0 font-medium text-ink tabular-nums">{plural(waiting.length, "finding")}</span>
          <span className="min-w-0 flex-1 truncate text-ink-2">
            {important ? `${important} important · ` : ""}from AI, waiting for your answer
          </span>
          <span className="ml-auto flex shrink-0 items-center gap-1">
            <AcceptSome waiting={waiting} />
            <Button tone="primary" size="sm" onClick={() => draftsService.focusAdjacentFinding(1)}>
              Go through them <ButtonKey tone="primary">⇧]</ButtonKey>
            </Button>
          </span>
        </>
      )}
    </section>
  );
}

/**
 * Every finding that waits, each ticked, to untick the ones you don't
 * want before they all become your comments at once.
 */
function AcceptSome({ waiting }: { waiting: Draft[] }) {
  const jobs = useService(IJobService);
  const [open, setOpen] = useState(false);
  const [left, setLeft] = useState<ReadonlySet<string>>(new Set());
  const picked = waiting.filter((d) => !left.has(d.id));
  return (
    <Popover.Root
      open={open}
      onOpenChange={(o) => {
        setOpen(o);
        if (o) setLeft(new Set());
      }}
    >
      <Tooltip label="Pick which become your comments">
        <Popover.Trigger
          render={
            <Button tone="ghost" size="sm">
              Accept all
            </Button>
          }
        />
      </Tooltip>
      <Popover.Portal>
        <Popover.Positioner side="bottom" align="end" sideOffset={6} collisionPadding={8} className="z-50">
          {/* Focus lands on Accept, so Enter accepts them all as the button did before. */}
          <Popover.Popup
            initialFocus={() => document.querySelector<HTMLElement>("[data-accept-findings]") ?? true}
            className={`w-[min(440px,calc(100vw-16px))] ${POPUP}`}
          >
            <Popover.Title className="px-3 pt-2.5 pb-1.5 text-caption text-ink-3">
              {picked.length} of {plural(waiting.length, "finding")}
            </Popover.Title>
            <ul className="max-h-72 overflow-y-auto px-1">
              {waiting.map((d) => (
                <li key={d.id}>
                  <label className="flex h-8 cursor-pointer items-center gap-2.5 rounded-control px-2 text-caption transition-colors hover:bg-hover">
                    <input
                      type="checkbox"
                      className="peer sr-only"
                      checked={!left.has(d.id)}
                      onChange={(e) =>
                        setLeft((was) => {
                          const next = new Set(was);
                          if (e.target.checked) next.delete(d.id);
                          else next.add(d.id);
                          return next;
                        })
                      }
                    />
                    {/* The box nit draws: the browser's own doesn't take the theme. */}
                    <span
                      aria-hidden
                      className="flex size-3.5 shrink-0 items-center justify-center rounded-chip text-on-accent ring ring-line-strong transition-colors peer-checked:bg-accent-solid peer-checked:ring-accent-solid peer-focus-visible:shadow-focus-field [&>svg]:opacity-0 peer-checked:[&>svg]:opacity-100"
                    >
                      <Check width={12} height={12} />
                    </span>
                    <span
                      className={`size-1.5 shrink-0 rounded-full ${d.proposal?.severity === "important" ? "bg-red" : "bg-line-strong"}`}
                      aria-hidden
                    />
                    <span className="min-w-0 flex-1 truncate text-ink-2">{titleOf(d.body)}</span>
                    <span className="shrink-0 font-mono text-ink-3">
                      {basename(d.path)}
                      {d.start ? `:${d.start}` : ""}
                    </span>
                  </label>
                </li>
              ))}
            </ul>
            <div className="mt-1 flex items-center justify-end gap-1.5 px-2 py-2 shadow-hairline-t">
              <Button tone="ghost" size="sm" onClick={() => setOpen(false)}>
                Cancel
              </Button>
              <Button
                data-accept-findings=""
                tone="primary"
                size="sm"
                disabled={!picked.length}
                onClick={() => {
                  jobs.acceptAll(picked.map((d) => d.id));
                  setOpen(false);
                }}
              >
                Accept {picked.length}
              </Button>
            </div>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
