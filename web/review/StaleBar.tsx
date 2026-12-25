import type { ReactNode } from "react";
import { barOf, isReplyKey, newsPaths } from "../platform/agentNews";
import { IAgentService } from "../platform/agentService";
import { changeText } from "../platform/live";
import { IReviewService } from "../platform/reviewService";
import { useStore } from "../platform/state";
import { useService } from "../platform/useService";
import { Button, ButtonKey } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import { Refresh, Xmark } from "../ui/icons";
import { basename } from "../ui/paths";
import { Tooltip } from "../ui/Tooltip";
import { Shimmer } from "../ui/Working";
import { ConnectionBar } from "./ConnectionBar";

/**
 * The code changed underneath the review: a bar in the middle of the top bar says so. It takes its
 * place in the row, so the path beside it shortens and nothing is covered.
 *
 * Nothing is swapped in while you read, with one exception: what your coding agent changed for a
 * comment comes in with its answer, or the answer would sit over the code it says it fixed. That
 * waits too while you are writing. A refresh keeps drafts and viewed marks.
 */
export function StaleBar() {
  const bar = useStore(barOf);
  const unreachable = useStore((s) => s.unreachable);
  // A refresh needs nit: while it isn't answering, that is what the bar says.
  if (unreachable) return <ConnectionBar />;
  if (bar === "stale") return <OutOfDate />;
  if (bar === "working") return <AgentWorking />;
  if (bar === "waiting") return <AgentWaits />;
  if (bar === "changed") return <AgentChanged />;
  return null;
}

/** Its auto margin and the one on the controls after it share the free room: it sits between. */
const Bar = ({ children }: { children: ReactNode }) => (
  <output className="ml-auto flex h-8 shrink-0 items-center gap-2.5 rounded-card bg-surface pr-0.5 pl-2.5 whitespace-nowrap shadow-raised">
    {children}
  </output>
);

const Marble = () => <span aria-hidden className="marble size-4 shrink-0 rounded-full" />;

function OutOfDate() {
  const review = useService(IReviewService);
  const stale = useStore((s) => s.stale);
  if (!stale) return null;
  return (
    <Bar>
      <span className="flex items-center gap-2 text-body @max-2xl/pane:hidden">
        <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-orange" />
        <span className="font-medium text-ink">Out of date</span>
        <span className="text-ink-2 @max-4xl/pane:hidden">{changeText(stale)}</span>
      </span>
      <Button tone="primary" onClick={() => review.refreshFromCode()}>
        <Refresh width={14} height={14} />
        Refresh <ButtonKey tone="primary">R</ButtonKey>
      </Button>
    </Bar>
  );
}

/** Your agent is changing the code: only said. Pressed, what it has so far comes in, so one that stopped leaves nothing stuck. */
function AgentWorking() {
  const review = useService(IReviewService);
  const files = useStore((s) => s.stale?.agent);
  if (!files?.length) return null;
  return (
    <Tooltip label="Comes in when it answers. Press to see it now.">
      <button
        type="button"
        aria-label="Your agent is editing. See it now."
        onClick={() => void review.refreshFromCode()}
        className="ml-auto flex h-8 shrink-0 items-center gap-2 rounded-card px-2.5 text-body whitespace-nowrap text-ink-2 transition-colors hover:bg-hover hover:text-ink"
      >
        <Marble />
        <Shimmer className="@max-2xl/pane:hidden">
          Agent editing {files.length === 1 ? basename(files[0]) : `${files.length} files`}
        </Shimmer>
      </button>
    </Tooltip>
  );
}

function AgentChangedFiles() {
  const count = useStore((s) => newsPaths(s).length);
  return (
    <span className="flex items-center gap-2 text-body text-ink-2">
      <Marble />
      <span className="@max-3xl/pane:hidden">Agent changed</span>
      <span className="-ml-0.5 font-medium text-ink tabular-nums @max-3xl/pane:ml-0">
        {count} {count === 1 ? "file" : "files"}
      </span>
    </span>
  );
}

/** Your agent answered while you write: the code stays still under you until you send or cancel. */
function AgentWaits() {
  const agent = useService(IAgentService);
  return (
    <Bar>
      <AgentChangedFiles />
      <Tooltip label="Comes in when you're done writing. Update now if you'd rather see it first.">
        <Button tone="ghost" onClick={() => agent.bringIn()}>
          Update
        </Button>
      </Tooltip>
    </Bar>
  );
}

function AgentChanged() {
  const agent = useService(IAgentService);
  // With a thread in focus R replies to it.
  const taken = useStore(isReplyKey);
  return (
    <Bar>
      <AgentChangedFiles />
      <span className="flex items-center">
        <Button tone="ghost" onClick={() => agent.showAnswers()}>
          Show {taken ? null : <ButtonKey>R</ButtonKey>}
        </Button>
        <IconButton label="Dismiss" size="sm" onClick={() => agent.dismissNews()}>
          <Xmark />
        </IconButton>
      </span>
    </Bar>
  );
}
