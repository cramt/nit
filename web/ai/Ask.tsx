import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { retryEachFrame, scheduleAtNextFrame } from "../base/async";
import { Mark, MESSAGE_WIDTH, MessageLine, MessageSlot } from "../conversation/Message";
import { IAgentService } from "../platform/agentService";
import { IJobService } from "../platform/jobService";
import { INavigationService } from "../platform/navigationService";
import { aiRunsQuery } from "../platform/query";
import { IReviewService } from "../platform/reviewService";
import { setState, useStore } from "../platform/state";
import { CODEX_KEY_ERROR, CODEX_SIGN_IN_ERROR } from "../platform/types";
import { useService } from "../platform/useService";
import { OneAsk } from "../ui/Asks";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import { ArrowUp, Page, ReturnArrow, Sparks, Trash, Xmark } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { basename } from "../ui/paths";
import { Tooltip } from "../ui/Tooltip";
import { Pixels, Shimmer } from "../ui/Working";
import { completed, completingAt, matching, modelLabel } from "./promptBar";
import { StopButton } from "./StopButton";

/** Pierre mounts what it draws a frame or two late: focusing it is tried this many frames. */
const FOCUS_TRIES = 20;

const Markdown = lazy(() => import("../conversation/Markdown").then((m) => ({ default: m.Markdown })));

const STARTERS = [
  "What could go wrong here?",
  "Explain this change",
  "Who relies on this?",
  "Does this follow the project's guidelines?",
];

const TOOL_VERB: Record<string, string> = {
  Read: "Reading",
  Grep: "Searching for",
  Glob: "Looking for",
  grep: "Searching for",
  multi_grep: "Searching for",
  find_files: "Looking for",
  read_file: "Reading",
  read_guideline: "Reading the guideline",
  file_diff: "Reading the diff of",
  read: "Reading",
  diff: "Reading the diff of",
  symbol: "Looking up",
  search: "Searching for",
  impact: "Weighing what it can break",
  checks: "Reading CI",
  source: "Reading the dependency's source",
  guideline: "Reading the guideline",
};

const linesOf = (a: { start: number; end: number }) =>
  a.start === a.end ? `line ${a.start}` : `lines ${a.start}–${a.end}`;

/** The files an answer read, as chips that open them: "Read 4 files  a.ts  b.rs  +2". */
function Sources({ reads }: { reads: string[] }) {
  const navigation = useService(INavigationService);
  const shown = reads.slice(0, 3);
  return (
    <div className="mt-2 flex min-w-0 flex-wrap items-center gap-1 text-caption text-ink-3">
      <span className="mr-0.5">
        Read {reads.length} {reads.length === 1 ? "file" : "files"}
      </span>
      {shown.map((r) => {
        const [, path = r, line] = /^(.*?)(?::(\d+))?(?:-\d+)?$/.exec(r) ?? [];
        return (
          <button
            key={r}
            type="button"
            title={r}
            onClick={() => navigation.openLocation({ path, line: Number(line ?? 1) })}
            className="flex h-5 items-center gap-1 rounded-chip bg-selected px-1.5 font-mono text-micro text-ink-2 transition-colors hover:text-ink"
          >
            <Page width={12} height={12} className="text-ink-3" />
            {basename(path)}
          </button>
        );
      })}
      {reads.length > shown.length ? <span>+{reads.length - shown.length}</span> : null}
    </div>
  );
}

/** One question and its answer. */
function Turn({ question, answer, streaming = false }: { question: string; answer: string; streaming?: boolean }) {
  return (
    <div className="py-2 first:pt-0 [&+&]:shadow-hairline-t">
      <p className="mb-1.5 text-body text-ink-3">{question}</p>
      {answer ? (
        <div className="text-body">
          <Suspense fallback={<p className="whitespace-pre-wrap">{answer}</p>}>
            <Markdown source={answer} streaming={streaming} />
          </Suspense>
        </div>
      ) : null}
    </div>
  );
}

/**
 * Ask Claude about the selected lines, right under them: the answer streams in, grounded in
 * the code it reads and the project's guidelines. The conversation is kept for the review, so
 * coming back to these lines shows it again, and a follow-up continues it. "Comment with this"
 * turns the latest answer into your draft.
 */
export function AskAnnotation() {
  const jobs = useService(IJobService);
  const agentService = useService(IAgentService);
  const review = useService(IReviewService);
  const at = useStore((s) => s.asking);
  const job = useStore((s) => s.job);
  const activity = useStore((s) => s.agentActivity);
  // A conversation reopened from the list (maybe outdated), else the current one on these lines.
  const thread = useStore((s) =>
    s.asking?.thread
      ? s.asks.find((t) => t.id === s.asking?.thread)
      : s.asking
        ? review.findAskAt(s.asking)
        : undefined,
  );
  const [text, setText] = useState("");
  // Where the caret is, for the @ and / completions, and which one of them is picked.
  const [caret, setCaret] = useState(0);
  const [picked, setPicked] = useState(0);
  const [dismissedAt, setDismissedAt] = useState<number | null>(null);
  const files = useStore((s) => s.files);
  const prefs = useStore((s) => s.prefs);
  const input = useRef<HTMLTextAreaElement>(null);
  // Nothing can run AI on this machine yet: the box says so before you ask, with the way to set it up.
  const ai = useQuery(aiRunsQuery);
  const noAi = ai.data?.runs === null ? ai.data.why : null;

  const here =
    job?.kind === "ask" &&
    at &&
    job.at?.path === at.path &&
    job.at.side === at.side &&
    job.at.start === at.start &&
    job.at.end === at.end
      ? job
      : null;
  const running = here?.state === "running";
  const lastTool = [...activity].reverse().find((a) => a.kind === "tool");
  // Once saved, a finished answer is the thread's last turn; don't show it twice.
  const saved = thread?.turns.at(-1);
  const live =
    here && !(here.state === "done" && saved?.question === here.question && saved.answer === here.answer.trim())
      ? here
      : null;
  const latest = live?.state === "done" ? live.answer : saved?.answer;

  // Pierre mounts annotations a frame or two late; keep trying until focus lands.
  useEffect(() => {
    const focusing = retryEachFrame(() => {
      input.current?.focus({ preventScroll: true });
      return document.activeElement === input.current;
    }, FOCUS_TRIES);
    return () => focusing.dispose();
  }, []);

  if (!at) return null;
  const where = linesOf(at);
  const send = (q: string) => {
    if (!q.trim() || running) return;
    void jobs.ask(q);
    setText("");
  };
  const close = () => {
    if (running) void agentService.stop();
    setState({ asking: null });
  };
  const talked = !!thread?.turns.length || !!live;
  // @ names a changed file, a leading / picks one of the starter questions.
  const completing = completingAt(text, caret);
  const options =
    !completing || completing.from === dismissedAt
      ? []
      : completing.kind === "file"
        ? matching(
            files.map((f) => f.name),
            completing.query,
          )
        : matching(STARTERS, completing.query, STARTERS.length);
  const pick = (option: string) => {
    if (!completing) return;
    if (completing.kind === "command") return send(option);
    const next = completed(text, caret, completing.from, option);
    setText(next.text);
    setCaret(next.caret);
    scheduleAtNextFrame(() => input.current?.setSelectionRange(next.caret, next.caret));
  };
  const model = modelLabel(ai.data, prefs);
  // What it read for this answer, and what's left to ask.
  const sources = [
    ...new Set(
      activity.flatMap((a) =>
        a.kind === "tool" && /read|diff/i.test(a.tool) && a.target.includes(".") ? [a.target] : [],
      ),
    ),
  ];
  const asked = new Set([...(thread?.turns.map((t) => t.question) ?? []), live?.question ?? ""]);
  const followUps = STARTERS.filter((q) => !asked.has(q)).slice(0, 2);

  return (
    <MessageSlot>
      <section
        aria-label={`Ask AI about ${where}`}
        className={`${MESSAGE_WIDTH} overflow-hidden rounded-card bg-surface shadow-raised-accent`}
      >
        <header className="flex h-9 items-center gap-2.5 pr-2 pl-3 text-caption">
          {Mark.ai}
          <span className="shrink-0 font-medium whitespace-nowrap text-ink">Ask AI</span>
          <span className="min-w-0 truncate whitespace-nowrap text-ink-3">{where}</span>
          <span className="ml-auto flex shrink-0 items-center gap-1">
            {thread && !running ? (
              <IconButton
                label="Delete this conversation"
                onClick={() => {
                  review.deleteAsk(thread.id);
                  setState({ asking: null });
                }}
              >
                <Trash />
              </IconButton>
            ) : null}
            <Kbd k="Esc" quiet />
            <IconButton label="Close" keys="Esc" onClick={close}>
              <Xmark />
            </IconButton>
          </span>
        </header>

        {talked ? (
          <div className="max-h-[60vh] overflow-y-auto px-3 pb-2.5">
            {thread?.outdated ? (
              <p className="mb-2 flex items-baseline gap-1.5 rounded-control bg-orange-tint px-2.5 py-1.5 text-caption">
                <span className="shrink-0 font-medium text-orange-ink">Outdated</span>
                <span className="text-pretty text-ink-2">
                  These lines have changed. A follow-up starts a new conversation about them as they are now.
                </span>
              </p>
            ) : null}
            {thread?.turns.map((t) => (
              <Turn key={t.at} question={t.question} answer={t.answer} />
            ))}
            {live ? <Turn question={live.question ?? ""} answer={live.answer} streaming={running} /> : null}
            {running ? (
              // What Claude is doing right now, under the answer it's writing.
              <output className="flex h-6 min-w-0 items-center gap-2 text-caption">
                <Pixels />
                <Shimmer className="shrink-0 font-medium">
                  {lastTool?.kind === "tool" ? (TOOL_VERB[lastTool.tool] ?? lastTool.tool) : "Thinking"}
                </Shimmer>
                {lastTool?.kind === "tool" && lastTool.target ? (
                  <span className="h-5 min-w-0 truncate rounded-chip bg-selected px-1.5 font-mono text-micro leading-5 text-ink-2">
                    {lastTool.target}
                  </span>
                ) : null}
              </output>
            ) : null}
            {live?.state === "failed" ? (
              <p className="mt-1 text-body text-red">
                {live.error ?? "AI couldn't answer."}
                {live.error === CODEX_SIGN_IN_ERROR || live.error === CODEX_KEY_ERROR ? (
                  <span className="block text-ink-3">
                    Run <code className="font-mono">codex login</code> in a terminal, or add an OpenAI key in{" "}
                    <button
                      type="button"
                      className="text-accent-ink hover:underline"
                      onClick={() => setState({ settingsOpen: true, settingsSection: "reviewer" })}
                    >
                      Settings → AI
                    </button>
                    .
                  </span>
                ) : null}
                {/* The question left the box when it was sent: asking it again is one press, not retyping. */}
                {live.question ? (
                  <Button tone="secondary" size="sm" className="mt-2 block" onClick={() => send(live.question ?? "")}>
                    Ask again
                  </Button>
                ) : null}
              </p>
            ) : null}
            {!running && latest && live?.state === "done" && sources.length ? <Sources reads={sources} /> : null}
            {!running && latest ? (
              <div className="mt-2 flex items-center gap-1.5">
                <Button tone="secondary" size="sm" onClick={() => jobs.commentFromAnswer(latest)}>
                  Comment with this
                </Button>
                {live?.guidelines.inline.length ? (
                  <span className="ml-auto truncate text-caption text-ink-3" title={live.guidelines.inline.join("\n")}>
                    Used {live.guidelines.inline.length} project{" "}
                    {live.guidelines.inline.length === 1 ? "guideline" : "guidelines"}
                  </span>
                ) : null}
              </div>
            ) : null}
            {!running && latest && followUps.length && !noAi ? (
              <div className="mt-3">
                <p className="mb-1 text-caption text-ink-3">Follow-ups</p>
                {followUps.map((q) => (
                  <button
                    key={q}
                    type="button"
                    onClick={() => send(q)}
                    className="flex h-8 w-full items-center gap-2 rounded-control px-1 text-left text-body text-ink-2 transition-colors not-last:shadow-hairline-b hover:text-ink"
                  >
                    <ReturnArrow width={14} height={14} className="shrink-0 text-ink-3" />
                    <span className="min-w-0 truncate">{q}</span>
                  </button>
                ))}
              </div>
            ) : null}
          </div>
        ) : noAi || options.length ? null : (
          <div className="flex flex-wrap gap-1.5 px-3 pb-2.5">
            {STARTERS.map((q) => (
              <button
                key={q}
                type="button"
                onClick={() => send(q)}
                className="h-6 rounded-chip bg-hover px-2 text-caption text-ink-2 transition-colors hover:bg-selected hover:text-ink"
              >
                {q}
              </button>
            ))}
          </div>
        )}

        {noAi ? (
          <div className="px-3 pt-0.5 pb-3">
            <OneAsk
              bare
              title="Set up AI to ask about this"
              action={
                <Button
                  tone="primary"
                  size="sm"
                  onClick={() => setState({ settingsOpen: true, settingsSection: "reviewer" })}
                >
                  Set up AI
                </Button>
              }
              onLater={close}
            >
              {noAi}
            </OneAsk>
          </div>
        ) : (
          <div className="bg-inset shadow-hairline-t">
            {options.length ? (
              <div
                role="listbox"
                aria-label={completing?.kind === "file" ? "Changed files" : "Questions"}
                className="p-1 shadow-hairline-b"
              >
                {options.map((o, i) => (
                  <div
                    key={o}
                    role="option"
                    tabIndex={-1}
                    aria-selected={i === Math.min(picked, options.length - 1)}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => pick(o)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") pick(o);
                    }}
                    onMouseMove={() => setPicked(i)}
                    className="flex h-7 cursor-default items-center gap-2 rounded-control px-2 text-caption text-ink-2 aria-selected:bg-selected aria-selected:text-ink"
                  >
                    {completing?.kind === "file" ? (
                      <>
                        <Page width={14} height={14} className="shrink-0 text-ink-3" />
                        <span className="shrink-0 font-medium">{basename(o)}</span>
                        <span className="min-w-0 truncate font-mono text-ink-3 [direction:rtl]">{o}</span>
                      </>
                    ) : (
                      <>
                        <span className="font-mono text-ink-3">/</span>
                        <span className="truncate">{o}</span>
                      </>
                    )}
                  </div>
                ))}
              </div>
            ) : null}
            <div className="flex min-h-9 items-end gap-2 py-1 pr-2 pl-3">
              <textarea
                ref={input}
                value={text}
                rows={1}
                onChange={(e) => {
                  setText(e.target.value);
                  setCaret(e.target.selectionStart);
                  setPicked(0);
                }}
                onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
                onKeyDown={(e) => {
                  const choice = options[Math.min(picked, options.length - 1)];
                  if (choice && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
                    e.preventDefault();
                    const step = e.key === "ArrowDown" ? 1 : options.length - 1;
                    setPicked((p) => (Math.min(p, options.length - 1) + step) % options.length);
                  } else if (choice && (e.key === "Tab" || (e.key === "Enter" && !e.nativeEvent.isComposing))) {
                    e.preventDefault();
                    pick(choice);
                  } else if (choice && e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    setDismissedAt(completing?.from ?? null);
                  } else if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    send(text);
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    close();
                  }
                }}
                placeholder={talked ? "Ask a follow-up…" : `Ask about ${where}, or type @ or /`}
                aria-label="Question for AI"
                className="max-h-32 min-h-6 flex-1 resize-none bg-transparent text-body leading-6 text-ink outline-none placeholder:text-ink-3 [field-sizing:content]"
              />
              {model && !running ? (
                <Tooltip label="Which AI answers: change it in Settings" side="top">
                  <button
                    type="button"
                    onClick={() => setState({ settingsOpen: true, settingsSection: "reviewer" })}
                    className="mb-0.5 flex h-6 max-w-32 shrink-0 items-center rounded-chip px-1.5 text-caption text-ink-3 transition-colors hover:bg-hover hover:text-ink"
                  >
                    <span className="truncate">{model}</span>
                  </button>
                </Tooltip>
              ) : null}
              {running ? (
                <StopButton tone="ghost" size="sm" />
              ) : (
                <IconButton label="Ask" keys="Enter" onClick={() => send(text)} disabled={!text.trim()}>
                  <ArrowUp />
                </IconButton>
              )}
            </div>
          </div>
        )}
      </section>
    </MessageSlot>
  );
}

/**
 * Where you talked with Claude, folded to one quiet line under the lines: the last question and
 * how many. Opening it shows the whole conversation again.
 */
export function AskChip({ id }: { id: string }) {
  const t = useStore((s) => s.asks.find((x) => x.id === id));
  if (!t) return null;
  const last = t.turns.at(-1);
  return (
    <MessageSlot>
      <MessageLine
        mark={<Sparks className="text-accent-ink" />}
        label="Asked AI"
        text={last?.question}
        onClick={() => setState({ asking: { path: t.path, side: t.side, start: t.start, end: t.end }, peek: null })}
        trailing={
          t.turns.length > 1 ? (
            <span className="shrink-0 text-ink-3 tabular-nums">+{t.turns.length - 1}</span>
          ) : undefined
        }
      />
    </MessageSlot>
  );
}
