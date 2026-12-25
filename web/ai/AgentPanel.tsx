import { type ReactNode, useState } from "react";
import { ago } from "../conversation/Comments";
import { titleOf } from "../conversation/review";
import { HelpLink } from "../docs/HelpLink";
import { IAgentService } from "../platform/agentService";
import { IClipboardService } from "../platform/clipboardService";
import { IDraftsService, isWaiting } from "../platform/draftsService";
import { IJobService } from "../platform/jobService";
import type { AgentActivity } from "../platform/state";
import { getState, setState, useStore } from "../platform/state";
import type { AgentOutcome, AgentRun, CoReview, Job } from "../platform/types";
import { useService } from "../platform/useService";
import { Lapsed } from "../ui/Asks";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import {
  ChatBubble,
  CheckCircle,
  Copy,
  EditPencil,
  Eye,
  MinusCircle,
  NavArrowDown,
  Page,
  Search,
  Sparks,
  Terminal,
  Undo,
  Xmark,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { basename } from "../ui/paths";
import { SidePanel, SidePanelBody } from "../ui/SidePanel";
import { Tooltip } from "../ui/Tooltip";
import { Elapsed, Pixels, Shimmer } from "../ui/Working";
import { CoReviewButton } from "./CoReviewButton";
import { CoReviewCard, headline, LensChip, readLine } from "./CoReviewCard";
import { coReviewMarkdown } from "./coReviewReport";
import { StopButton } from "./StopButton";

/** What came of a comment, as the Comments list marks it: a check, a dash, a speech bubble. */
const OUTCOME_ICON: Record<AgentOutcome["status"], ReactNode> = {
  done: <CheckCircle width={14} height={14} className="text-green" />,
  skipped: <MinusCircle width={14} height={14} className="text-ink-3" />,
  question: <ChatBubble width={14} height={14} className="text-accent-ink" />,
};

const OUTCOME: Record<AgentOutcome["status"], { label: string; tone: string }> = {
  done: { label: "Applied", tone: "bg-green-tint text-green-ink" },
  skipped: { label: "Skipped", tone: "bg-selected text-ink-2" },
  question: { label: "Answered", tone: "bg-accent-tint text-accent-ink" },
};

/** Claude's note, with its `code` spans shown as code. */
export function Note({ text }: { text: string }) {
  return (
    <>
      {text.split(/(`[^`]+`)/).map((part, i) =>
        part.startsWith("`") && part.endsWith("`") && part.length > 2 ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: pieces of one fixed string
          <code key={i} className="rounded-chip bg-selected px-1 font-mono text-caption text-ink">
            {part.slice(1, -1)}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

export function OutcomeChip({ status }: { status: AgentOutcome["status"] }) {
  const o = OUTCOME[status];
  return (
    <span className={`flex h-5 shrink-0 items-center rounded-chip px-1.5 text-micro font-medium ${o.tone}`}>
      {o.label}
    </span>
  );
}

/** A step's verb and icon, whichever agent took it: Claude Code says `Read`, nit's own agent `read`. */
function toolOf(tool: string): { verb: string; icon: ReactNode } {
  switch (tool.toLowerCase()) {
    case "read":
      return { verb: "Read", icon: <Page /> };
    case "grep":
    case "glob":
    case "search":
      return { verb: "Search", icon: <Search /> };
    case "edit":
      return { verb: "Edit", icon: <EditPencil /> };
    case "write":
      return { verb: "Write", icon: <EditPencil /> };
    case "bash":
      return { verb: "Run", icon: <Terminal /> };
    default:
      return { verb: tool.charAt(0).toUpperCase() + tool.slice(1), icon: <Page /> };
  }
}

/** A step's target as its chip shows it: a file by its name and lines, anything else (a search, a command) whole. */
function chipOf(verb: string, target: string) {
  if (verb !== "Read" && verb !== "Edit" && verb !== "Write") return target;
  const [, path = target, lines = ""] = /^(.*?)(:\d+(?:-\d+)?)?$/.exec(target) ?? [];
  return `${basename(path)}${lines}`;
}

/** The steps shown before "N earlier": enough to follow along, not a log to scroll. */
const RECENT_STEPS = 8;

/**
 * What the agent did: a step a row, its verb and what it took it
 * on, and what it said between them. The step under way shimmers. Folds to its count.
 */
/** "9s", "1m 14s": how long a run took. */
const took = (ms: number) => {
  const s = Math.max(1, Math.round(ms / 1000));
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`;
};

function Steps({
  activity,
  running,
  span,
}: {
  activity: AgentActivity[];
  running: boolean;
  /** When the run the steps are of started and ended. */
  span: { since: number; until: number | null } | null;
}) {
  // Open while it works; a finished run's steps are a click away under what came of it.
  const [open, setOpen] = useState(running);
  // Folded the moment the run ends, as it is when the panel opens on a finished one.
  const [wasRunning, setWasRunning] = useState(running);
  if (wasRunning !== running) {
    setWasRunning(running);
    setOpen(running);
  }
  const [all, setAll] = useState(false);
  const earlier = all ? 0 : Math.max(0, activity.length - RECENT_STEPS);
  const tools = activity.filter((a) => a.kind === "tool").length;
  const notes = activity.length - tools;
  const label = [
    tools ? `${tools} ${tools === 1 ? "step" : "steps"}` : "",
    notes ? `${notes} ${notes === 1 ? "note" : "notes"}` : "",
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <section className="mb-3">
      {/* How long it worked, folded over the steps it took. */}
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="mx-1 flex h-7 items-center gap-1.5 rounded-control px-1.5 text-caption text-ink-3 transition-colors hover:bg-hover hover:text-ink-2"
      >
        <Sparks width={14} height={14} />
        {running ? (
          <Shimmer className="font-medium">Working</Shimmer>
        ) : span?.until ? (
          <span className="font-medium text-ink-2">Worked for {took(span.until - span.since)}</span>
        ) : null}
        <span>{label}</span>
        <NavArrowDown width={12} height={12} className={`transition ${open ? "rotate-180" : ""}`} />
      </button>
      {open ? (
        <ol className="mt-0.5 ml-4 border-l border-line">
          {earlier ? (
            <li>
              <button
                type="button"
                onClick={() => setAll(true)}
                className="ml-4 flex h-6 items-center rounded-control px-1.5 text-caption text-ink-3 transition-colors hover:bg-hover hover:text-ink-2"
              >
                {earlier} earlier
              </button>
            </li>
          ) : null}
          {activity.slice(earlier).map((a, j) => {
            const i = earlier + j;
            const now = running && i === activity.length - 1;
            if (a.kind === "text")
              return (
                <li key={i} className="flex gap-2 px-2 py-1">
                  <span className="flex h-5 w-4 shrink-0 items-center justify-center text-ink-3">
                    <Sparks width={14} height={14} />
                  </span>
                  <p className="line-clamp-3 min-w-0 text-caption leading-5 text-ink-2">
                    <Note text={a.text} />
                  </p>
                </li>
              );
            const { verb, icon } = toolOf(a.tool);
            return (
              <li key={i} className="flex h-7 min-w-0 items-center gap-2 px-2" title={a.target || undefined}>
                <span className="flex w-4 shrink-0 items-center justify-center text-ink-3 [&_svg]:size-3.5">
                  {icon}
                </span>
                <span className="shrink-0 text-caption font-medium text-ink">
                  {now ? <Shimmer>{verb}</Shimmer> : verb}
                </span>
                {a.target ? (
                  <span className="h-5 min-w-0 truncate rounded-chip bg-selected px-1.5 font-mono text-micro leading-5 text-ink-2">
                    {chipOf(verb, a.target)}
                  </span>
                ) : null}
              </li>
            );
          })}
        </ol>
      ) : null}
    </section>
  );
}

const seconds = (run: AgentRun) => Math.max(1, Math.round(((run.endedAt ?? Date.now()) - run.startedAt) / 1000));

/** One line under the title: what's happening, or what happened. */
function summary(run: AgentRun) {
  const n = run.drafts.length;
  if (run.state === "running") return `Applying ${n} ${n === 1 ? "comment" : "comments"}…`;
  if (run.state === "failed") return run.error ? `Couldn't finish: ${run.error}` : "Couldn't finish.";
  if (run.state === "undone") return "Undone";
  const done = run.outcomes.filter((o) => o.status === "done").length;
  const parts = [
    run.state === "stopped" ? "Stopped" : `Applied ${done} of ${n}`,
    `${run.files.length} ${run.files.length === 1 ? "file" : "files"}`,
    `${seconds(run)}s`,
    run.costUsd ? `$${run.costUsd.toFixed(2)}` : null,
  ];
  return parts.filter(Boolean).join(" · ");
}

function Section({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="mb-3">
      <div className="flex min-h-9 items-center gap-2 px-2 pt-1">
        <h3 className="min-w-0 flex-1 text-caption font-medium text-ink-3">{title}</h3>
        {action}
      </div>
      {children}
    </section>
  );
}

/** A running co-review in a line: its reviewers (each part of a large change, from each angle), and the files read so far. */
export function reviewProgress(job: Job): string {
  const p = job.progress;
  if (!p) return "Reading the diff…";
  const read = `${p.read} of ${p.files} files read`;
  return p.parts > 1 ? `${p.done} of ${p.parts} reviewers done · ${read}…` : `Reading the diff · ${read}…`;
}

/**
 * The co-review: while it runs, that it does; after, its card (what it read, what it let go,
 * what it couldn't check). The file list's foot comes here once no finding waits.
 */
function CoReviewSummary({ job, report }: { job: Job | null; report: CoReview | null }) {
  const waiting = useStore((s) => s.drafts.filter(isWaiting).length);
  const clipboard = useService(IClipboardService);
  const running = job?.state === "running";
  const progress = running ? job.progress : null;
  // The last one ended without a report of its own: say so above the report before it, if any.
  const ended = job?.state === "failed" || job?.state === "stopped" ? job : null;
  return (
    // Not while it runs: the footer's Stop is the one thing to do then.
    <Section title="Co-review" action={running ? null : <CoReviewButton />}>
      {running ? (
        <div className="mx-2 mb-1 rounded-card bg-inset px-3 py-2.5 ring ring-line">
          <output className="flex h-5 items-center gap-2" aria-label={reviewProgress(job)}>
            <Pixels />
            <Shimmer className="text-body font-medium">{progress ? "Reviewing" : "Reading the diff"}</Shimmer>
            <span className="flex-1" />
            <Elapsed since={job.startedAt} className="text-caption text-ink-3" />
          </output>
          {progress?.files ? (
            <>
              <div
                role="progressbar"
                aria-label="Files read"
                aria-valuemin={0}
                aria-valuemax={progress.files}
                aria-valuenow={progress.read}
                className="mt-2.5 h-1 overflow-hidden rounded-full bg-line"
              >
                <div
                  className="h-full origin-left rounded-full bg-accent transition-transform duration-300 ease-out"
                  style={{ transform: `scaleX(${Math.min(1, progress.read / progress.files)})` }}
                />
              </div>
              <div className="mt-2 flex h-4 items-center gap-2 text-caption text-ink-3 tabular-nums">
                {progress.parts > 1 ? (
                  <span className="flex items-center gap-1.5">
                    Reviewers
                    <span className="flex gap-1">
                      {Array.from({ length: progress.parts }, (_, i) => (
                        <span
                          // biome-ignore lint/suspicious/noArrayIndexKey: one dot a reviewer, in order
                          key={i}
                          className={`size-1.5 rounded-full ${i < progress.done ? "bg-green" : "bg-line-strong"}`}
                        />
                      ))}
                    </span>
                  </span>
                ) : null}
                <span className="flex-1" />
                {progress.read} of {progress.files} files
              </div>
            </>
          ) : null}
        </div>
      ) : null}
      {ended ? (
        <div className="mx-2 mb-2">
          <Lapsed
            status={ended.state === "failed" ? "Failed" : "Stopped"}
            tone={ended.state === "failed" ? "red" : "quiet"}
            reason={ended.state === "failed" ? (ended.error ?? "It ended before its report.") : null}
          >
            Started {ago(ended.startedAt)}
            {ended.endedAt ? ` · ran ${took(ended.endedAt - ended.startedAt)}` : ""}
          </Lapsed>
        </div>
      ) : null}
      {report && !running ? (
        <>
          <p className="flex items-center gap-2 px-2 pb-1 text-body font-medium leading-snug text-ink">
            <span className="min-w-0 flex-1">
              {headline(report, waiting)} · {readLine(report)}
            </span>
            <LensChip report={report} />
            <IconButton
              label="Copy as Markdown"
              size="sm"
              onClick={() =>
                clipboard.copy(
                  coReviewMarkdown(
                    report,
                    getState().drafts.filter((d) => d.proposal),
                  ),
                  "the co-review",
                )
              }
            >
              <Copy />
            </IconButton>
          </p>
          <CoReviewCard report={report} />
        </>
      ) : null}
      {!report && !running && !ended ? (
        <p className="px-2 pb-1 text-body leading-snug text-ink-3">No co-review yet.</p>
      ) : null}
    </Section>
  );
}

/**
 * Claude's pass over the drafts, from the right like the review sheet: live activity while it
 * works, then what it did with each comment, the files it changed, and undo.
 */
/**
 * The plan while Apply with AI works: each comment it was given is a step, and the
 * card counts the time. What came of each shows under Comments once it ends.
 */
function ApplyPlan({ run }: { run: AgentRun }) {
  const drafts = useStore((s) => s.drafts);
  const n = run.drafts.length;
  return (
    <div className="mx-2 mb-1 rounded-card bg-inset px-3 py-2.5 ring ring-line">
      <output className="flex h-5 items-center gap-2">
        <Pixels />
        <Shimmer className="text-body font-medium">Working through {n === 1 ? "it" : `${n} comments`}</Shimmer>
        <span className="flex-1" />
        <Elapsed since={run.startedAt} className="text-caption text-ink-3" />
      </output>
      <ol className="mt-2 ml-2 border-l border-line">
        {run.drafts.map((id) => {
          const d = drafts.find((x) => x.id === id);
          return (
            <li key={id} className="flex h-7 min-w-0 items-center gap-2.5 text-caption">
              <span className="-ml-1 size-2 shrink-0 rounded-full bg-inset ring ring-line-strong" aria-hidden />
              <span className="min-w-0 flex-1 truncate text-ink-2">{d ? titleOf(d.body) : "A resolved comment"}</span>
              {d ? (
                <span className="shrink-0 font-mono text-ink-3">
                  {basename(d.path)}
                  {d.start ? `:${d.start}` : ""}
                </span>
              ) : null}
            </li>
          );
        })}
      </ol>
    </div>
  );
}

export function AgentPanel() {
  const open = useStore((s) => s.agentOpen);
  // What it shows is read inside: closed, the panel follows nothing a review streams.
  return (
    <SidePanel open={open} onOpenChange={(o) => setState({ agentOpen: o })} width="w-[460px]">
      <AgentPanelBody />
    </SidePanel>
  );
}

function AgentPanelBody() {
  const jobs = useService(IJobService);
  const agentService = useService(IAgentService);
  const draftsService = useService(IDraftsService);
  const run = useStore((s) => s.agent);
  const activity = useStore((s) => s.agentActivity);
  const drafts = useStore((s) => s.drafts);
  const job = useStore((s) => s.job);
  const asks = useStore((s) => s.asks);
  const report = useStore((s) => s.data?.coreview ?? null);
  const running = run?.state === "running" || job?.state === "running";
  const reviewingNow = job?.kind === "review" && job.state === "running";

  return (
    <>
      <header className="flex h-12 shrink-0 items-center gap-3 px-4 shadow-hairline-b">
        <div className="min-w-0 flex-1">
          <SidePanel.Title className="text-title font-medium text-ink">AI</SidePanel.Title>
          <SidePanel.Description className="truncate text-caption text-ink-3 tabular-nums">
            {run ? summary(run) : "Your questions, co-review and applied comments"}
          </SidePanel.Description>
        </div>
        <HelpLink page="ai" label="Docs: ask and co-review" />
        <Kbd k="Esc" quiet />
        <IconButton label="Close" keys="Esc" onClick={() => setState({ agentOpen: false })}>
          <Xmark />
        </IconButton>
      </header>

      <SidePanelBody className="p-2">
        {run?.state === "running" ? (
          <Section title="Apply with AI">
            <ApplyPlan run={run} />
          </Section>
        ) : null}
        <CoReviewSummary job={job?.kind === "review" ? job : null} report={report} />
        {asks.length ? (
          <Section title="Questions">
            {asks.map((t) => (
              <button
                key={t.id}
                type="button"
                onClick={() => jobs.reopen(t)}
                className="flex w-full min-w-0 flex-col gap-0.5 rounded-control px-2 py-1.5 text-left transition-colors hover:wash-hover"
              >
                <span className="truncate text-body text-ink">{t.turns.at(-1)?.question}</span>
                <span className="truncate font-mono text-caption text-ink-3">
                  {t.path}:{t.start === t.end ? t.start : `${t.start}-${t.end}`}
                  {t.turns.length > 1 ? ` · ${t.turns.length} questions` : ""}
                  {t.outdated ? " · lines changed" : ""}
                </span>
              </button>
            ))}
          </Section>
        ) : null}
        {run && run.state !== "running" && run.outcomes.length ? (
          <Section title="Comments">
            {run.outcomes.map((o) => {
              const d = drafts.find((x) => x.id === o.id);
              return (
                <button
                  key={o.id}
                  type="button"
                  disabled={!d}
                  onClick={() => {
                    setState({ agentOpen: false, view: "review" });
                    if (d) draftsService.focusDraft(d.id);
                  }}
                  className="flex w-full items-start gap-2.5 rounded-control px-2 py-1.5 text-left transition-colors enabled:hover:bg-hover"
                >
                  <span className="flex h-5 w-4 shrink-0 items-center justify-center" title={OUTCOME[o.status].label}>
                    {OUTCOME_ICON[o.status]}
                    <span className="sr-only">{OUTCOME[o.status].label}: </span>
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block text-body leading-5 text-ink">
                      <Note text={o.note} />
                    </span>
                    <span className="block truncate font-mono text-caption text-ink-3">
                      {d ? `${basename(d.path)}${d.start ? `:${d.start}` : ""}` : "resolved"}
                    </span>
                  </span>
                </button>
              );
            })}
          </Section>
        ) : null}

        {run?.files.length ? (
          <Section title="Files changed">
            {/* One chip a file, its change in a letter. */}
            <div className="flex flex-wrap gap-1.5 px-2 pb-1">
              {run.files.map((f) => (
                <Tooltip key={f.path} label={f.path} side="top">
                  <span className="flex h-6 max-w-full items-center gap-1.5 rounded-chip bg-field px-2 font-mono text-caption text-ink-2 inset-ring inset-ring-line">
                    <span className="truncate">{basename(f.path)}</span>
                    <span
                      className={`font-medium ${
                        f.status === "A" ? "text-green" : f.status === "D" ? "text-red" : "text-orange"
                      }`}
                    >
                      {f.status}
                    </span>
                  </span>
                </Tooltip>
              ))}
            </div>
          </Section>
        ) : null}

        {activity.length ? (
          <Steps
            activity={activity}
            running={running}
            span={
              run && (!job || run.startedAt >= job.startedAt)
                ? { since: run.startedAt, until: run.endedAt }
                : job
                  ? { since: job.startedAt, until: job.endedAt }
                  : null
            }
          />
        ) : null}

        {!run && !running ? (
          <Section title="Applied comments">
            <p className="px-2 pb-1 text-body leading-snug text-ink-3">
              Nothing applied yet. Apply with AI is in the review sheet <Kbd k="Mod+Shift+Enter" />
            </p>
          </Section>
        ) : null}
      </SidePanelBody>

      <footer className="flex h-12 shrink-0 items-center gap-2 bg-inset px-4 shadow-hairline-t">
        <span className="min-w-0 flex-1 truncate text-caption text-ink-3">
          {reviewingNow ? "Reads only. No commands." : "Reads and edits files in this checkout only. No commands."}
        </span>
        {running ? (
          <StopButton tone="secondary" />
        ) : run?.files.length && run.state !== "undone" ? (
          <>
            <Button tone="ghost" onClick={() => agentService.undo()}>
              <Undo width={14} height={14} /> Undo
            </Button>
            <Button tone="primary" onClick={agentService.showChanges}>
              <Eye width={14} height={14} /> Show changes
            </Button>
          </>
        ) : null}
      </footer>
    </>
  );
}
