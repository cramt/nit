import { useEffect, useMemo, useRef } from "react";
import { CoReviewButton } from "../ai/CoReviewButton";
import { CoReviewLine } from "../ai/CoReviewLine";
import { ProChip, useProGate } from "../ai/ProChip";
import { disposableTimeout } from "../base/async";
import { IAgentService } from "../platform/agentService";
import { baseLabel, baseName, otherThanPullRequest } from "../platform/bases";
import { IClipboardService } from "../platform/clipboardService";
import { IDraftsService } from "../platform/draftsService";
import { IJobService } from "../platform/jobService";
import { getState, setState, useStore } from "../platform/state";
import type { AskThread, Draft } from "../platform/types";
import { useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import {
  ChatLines,
  Copy,
  EditPencil,
  GitPullRequest,
  Lock,
  OpenNewWindow,
  Sparks,
  WarningTriangle,
  Xmark,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { basename, dirname } from "../ui/paths";
import { SidePanel, SidePanelBody } from "../ui/SidePanel";
import { Tooltip } from "../ui/Tooltip";
import { ReviewSubmit } from "./ReviewSubmit";
import { draftsAsMarkdown, splitLabel } from "./review";
import { openSheet } from "./sheets";

const labelTone: Record<string, string> = {
  blocking: "bg-red-tint text-red-ink",
  issue: "bg-red-tint text-red-ink",
  question: "bg-accent-tint text-accent-ink",
  suggestion: "bg-green-tint text-green-ink",
  praise: "bg-green-tint text-green-ink",
};

const where = (d: Draft) =>
  d.replyTo ? "Reply" : d.start === 0 ? "File" : d.start === d.end ? `${d.end}` : `${d.start}–${d.end}`;

/** First line of a comment as plain text, for the list. */
const preview = (body: string) =>
  (body.split("\n").find((l) => l.trim()) ?? "")
    .replace(/`|\*\*|__|~~/g, "")
    .replace(/^\s*(#+|>|[-*+]( \[[ xX]\])?)\s+/, "")
    .trim();

/** The start of an answer across its lines, for a two-line preview. */
const gist = (body: string) =>
  body
    .split("\n")
    .map((l) => preview(l))
    .filter(Boolean)
    .join(" ")
    .slice(0, 300);

function copyAll(clipboard: IClipboardService) {
  const { files } = getState();
  const drafts = getState().drafts.filter((d) => !d.proposal);
  clipboard.copy(
    draftsAsMarkdown(
      drafts,
      files.map((f) => f.name),
    ),
    `${drafts.length} ${drafts.length === 1 ? "comment" : "comments"} as Markdown`,
  );
}

/**
 * Every draft in the review, grouped by file: check your review before it leaves your machine.
 */
/** Hands the comments to Claude instead of (or before) posting them. */
function ApplyButton({ primary = false }: { primary?: boolean }) {
  const agentService = useService(IAgentService);
  const count = useStore(
    (s) => s.drafts.filter((d) => !d.replyTo && !d.proposal && (d.body.trim() || d.suggestion !== null)).length,
  );
  const running = useStore((s) => s.agent?.state === "running");
  const gate = useProGate();
  return (
    <Tooltip
      label={
        running
          ? "AI is applying your comments"
          : count
            ? "Apply comments with AI"
            : "Write a comment first: AI makes the changes your comments ask for"
      }
      keys="Mod+Shift+a"
      side="top"
    >
      <Button
        tone={primary ? "primary" : "secondary"}
        disabled={!count || running}
        explained
        onClick={() => gate(() => agentService.apply())}
      >
        <Sparks width={14} height={14} /> {running ? "Applying…" : "Apply with AI"}
        <ProChip onAccent={primary} />
      </Button>
    </Tooltip>
  );
}

export function ReviewSheet() {
  const open = useStore((s) => s.reviewOpen);
  // What it shows is read inside: closed, the sheet doesn't follow each key typed in a comment.
  return (
    <SidePanel open={open} onOpenChange={(o) => setState({ reviewOpen: o })} width="w-[460px]">
      <ReviewSheetBody />
    </SidePanel>
  );
}

function ReviewSheetBody() {
  const draftsService = useService(IDraftsService);
  const clipboard = useService(IClipboardService);
  const everyDraft = useStore((s) => s.drafts);
  // A finding you dismissed is folded away in the code: it isn't part of what you are writing.
  const drafts = everyDraft.filter((d) => !d.proposal?.dismissed);
  const files = useStore((s) => s.files);
  const gh = useStore((s) => s.github);
  const pr = gh?.status === "ready" ? gh : null;
  // A sign-in is what is missing (not GitHub failing to answer, or a host nit doesn't read).
  const signedOut = useStore((s) => s.github?.status === "unavailable" && !!s.github.signedOut);
  // What AI proposed isn't a comment of yours until you accept it: counted apart, as the file list does.
  const mine = drafts.filter((d) => !d.proposal).length;
  const proposed = drafts.length - mine;
  const otherBase = useStore(otherThanPullRequest);
  const base = useStore((s) => s.data?.base ?? "");
  const behind = pr && (pr.local.dirty || pr.local.headSha !== pr.pr.headSha);

  // Your comments, and beside them your conversations with Claude: kept for you, never posted.
  const asks = useStore((s) => s.asks);
  const groups = useMemo(() => {
    const order = new Map(files.map((f, i) => [f.name, i]));
    const byFile = Map.groupBy(drafts, (d) => d.path);
    return [...byFile.entries()]
      .sort(([a], [b]) => (order.get(a) ?? 1e9) - (order.get(b) ?? 1e9))
      .map(([path, list]) => ({ path, list: list.toSorted((a, b) => a.start - b.start) }));
  }, [drafts, files]);
  const questions = useMemo(() => {
    const order = new Map(files.map((f, i) => [f.name, i]));
    return asks.toSorted((a, b) => (order.get(a.path) ?? 1e9) - (order.get(b.path) ?? 1e9) || a.start - b.start);
  }, [asks, files]);
  // Opened from the sidebar's questions button: start at them.
  const questionsRef = useRef<HTMLElement>(null);
  const at = useStore((s) => s.reviewAt);
  useEffect(() => {
    if (at !== "questions") return;
    const scrolling = disposableTimeout(() => {
      const el = questionsRef.current;
      // Scroll the list itself: the nearest box around the questions that scrolls.
      let box = el?.parentElement;
      while (box && box.scrollHeight <= box.clientHeight) box = box.parentElement;
      if (el && box) box.scrollTop = el.offsetTop - 12;
      setState({ reviewAt: null });
    }, 50);
    return () => scrolling.dispose();
  }, [at]);

  const go = (d: Draft) => {
    setState({ reviewOpen: false });
    draftsService.focusDraft(d.id);
  };

  return (
    <>
      <header className="flex h-12 shrink-0 items-center gap-3 px-4 shadow-hairline-b">
        <div className="min-w-0 flex-1">
          <SidePanel.Title className="text-title font-medium text-ink">Review</SidePanel.Title>
          <SidePanel.Description className="truncate text-caption text-ink-3 tabular-nums">
            {pr ? (
              <a
                href={pr.pr.url}
                target="_blank"
                rel="noreferrer noopener"
                className="inline-flex items-center gap-1 hover:text-ink-2"
              >
                #{pr.pr.number} {pr.pr.title} <OpenNewWindow width={12} height={12} />
              </a>
            ) : (
              <>
                {mine} {mine === 1 ? "comment" : "comments"}
                {proposed ? ` · ${proposed} proposed` : ""} in {groups.length} {groups.length === 1 ? "file" : "files"}
              </>
            )}
          </SidePanel.Description>
        </div>
        {pr ? (
          <IconButton label="Pull request: description, checks, your review" onClick={() => openSheet("pr")}>
            <GitPullRequest />
          </IconButton>
        ) : null}
        <Kbd k="Esc" quiet />
        <IconButton label="Close" keys="Esc" onClick={() => setState({ reviewOpen: false })}>
          <Xmark />
        </IconButton>
      </header>

      {behind || otherBase ? (
        <div className="flex gap-2 bg-orange-tint px-4 py-2.5 text-caption text-ink-2 shadow-hairline-b">
          <WarningTriangle width={14} height={14} className="mt-px shrink-0 text-orange-ink" />
          <span>
            {otherBase
              ? `Compared with ${baseLabel(base)}, not the pull request's ${baseName(otherBase)}`
              : pr?.local.dirty
                ? "You have uncommitted changes"
                : "Your branch isn't at the pull request's latest commit"}
            . Comments on lines GitHub can't find post as file comments that name the line.
          </span>
        </div>
      ) : null}
      <SidePanelBody className="flex flex-col gap-2 px-4 py-3">
        <div className="empty:hidden">
          <CoReviewLine />
        </div>
        {groups.length || questions.length ? null : (
          <div className="flex flex-col items-center gap-1 px-6 py-16 text-center">
            <span className="mb-2 flex size-9 items-center justify-center rounded-card bg-field text-ink-3 inset-ring inset-ring-line">
              <ChatLines width={16} height={16} />
            </span>
            <span className="text-ink-2">{pr ? "No pending comments" : "No comments yet"}</span>
            <span className="text-caption text-ink-3">
              Press <Kbd k="c" bound /> on a line to start one.
              {pr ? " A review can approve or request changes without any." : null}
            </span>
          </div>
        )}
        {groups.map(({ path, list }) => (
          // Each file a card, its comments rows in it.
          <section key={path} className="rounded-card bg-inset p-1 ring ring-line">
            <div className="flex h-7 items-baseline gap-1.5 px-2 pt-1.5">
              <span className="shrink-0 text-body font-medium text-ink">{basename(path)}</span>
              <span className="min-w-0 truncate text-caption text-ink-3">{dirname(path).replace(/\/$/, "")}</span>
              <span className="ml-auto shrink-0 text-caption text-ink-3 tabular-nums">{list.length}</span>
            </div>
            {list.map((d) => {
              const { label, rest } = splitLabel(d.body);
              return (
                <button
                  key={d.id}
                  type="button"
                  onClick={() => go(d)}
                  className="flex w-full items-start gap-3 rounded-control px-2 py-2 text-left transition-colors hover:wash-hover"
                >
                  <span className="min-w-0 flex-1">
                    <span className="line-clamp-2 text-body leading-5 text-ink">
                      {label ? (
                        <span
                          className={`mr-1.5 inline-flex h-4.5 items-center rounded-chip px-1.5 align-[1px] text-micro font-medium ${labelTone[label] ?? "bg-selected text-ink-2"}`}
                        >
                          {label}
                        </span>
                      ) : null}
                      {gist(rest) || (d.suggestion !== null ? "Suggested change" : "Empty comment")}
                    </span>
                    {d.suggestion !== null && gist(rest) ? (
                      <span className="mt-1 flex items-center gap-1 text-caption text-green">
                        <EditPencil width={12} height={12} /> Suggests a change
                      </span>
                    ) : null}
                  </span>
                  <span className="flex h-5 shrink-0 items-center gap-1.5 text-caption whitespace-nowrap text-ink-3 tabular-nums">
                    {d.proposal ? (
                      <Tooltip label="Proposed by AI: accept it on the card to post it">
                        <Sparks width={14} height={14} className="text-accent-ink" />
                      </Tooltip>
                    ) : null}
                    {where(d)}
                  </span>
                </button>
              );
            })}
          </section>
        ))}
        {questions.length ? (
          <section ref={questionsRef} className="rounded-card bg-inset p-1 ring ring-line">
            <div className="flex h-7 items-center gap-1.5 px-2 pt-1">
              <Sparks width={14} height={14} className="text-accent-ink" />
              <span className="text-body font-medium text-ink">Your questions</span>
              <span className="text-caption text-ink-3 tabular-nums">{questions.length}</span>
              <span className="ml-auto flex items-center gap-1 text-caption text-ink-3">
                <Lock width={12} height={12} /> Only you see these
              </span>
            </div>
            {questions.map((t) => (
              <AskRow key={t.id} t={t} />
            ))}
          </section>
        ) : null}
      </SidePanelBody>

      {pr ? (
        <footer className="shrink-0 bg-inset shadow-hairline-t">
          <div className="flex h-11 items-center justify-end gap-1.5 px-4 shadow-hairline-b">
            <IconButton label="Copy as Markdown" onClick={() => copyAll(clipboard)} side="top">
              <Copy />
            </IconButton>
            <CoReviewButton />
            <ApplyButton />
          </div>
          <div className="px-4 pt-3 pb-3">
            <ReviewSubmit gh={pr} />
          </div>
        </footer>
      ) : (
        <footer className="@container/foot flex h-12 shrink-0 items-center justify-end gap-3 bg-inset px-4 shadow-hairline-t">
          {/* A sheet on a phone is 380px: the status gives way, then the copy button's label. */}
          <span
            className="min-w-0 flex-1 truncate text-caption text-ink-3 @max-[26rem]/foot:hidden"
            title={gh?.status === "unavailable" ? gh.reason : ""}
          >
            {gh?.status === "unavailable" ? gh.reason : "Looking for the pull request…"}
          </span>
          {signedOut ? (
            <Button tone="secondary" onClick={() => setState({ settingsOpen: true, settingsSection: "github" })}>
              Sign in to GitHub
            </Button>
          ) : null}
          <Tooltip label={drafts.length ? "Every comment, as Markdown" : "No comments to copy yet"} side="top">
            <Button tone="secondary" onClick={() => copyAll(clipboard)} disabled={!drafts.length} explained>
              <Copy width={14} height={14} /> <span className="@max-[26rem]/foot:sr-only">Copy as Markdown</span>
            </Button>
          </Tooltip>
          <CoReviewButton />
          <ApplyButton primary />
        </footer>
      )}
    </>
  );
}

/** One conversation with Claude: the last question, the start of the answer, and where it was asked. */
function AskRow({ t }: { t: AskThread }) {
  const jobs = useService(IJobService);
  const last = t.turns.at(-1);
  return (
    <button
      type="button"
      onClick={() => {
        setState({ reviewOpen: false });
        jobs.reopen(t);
      }}
      className="block w-full rounded-control px-2 py-2 text-left transition-colors hover:bg-hover"
    >
      <span className="block truncate text-body text-ink">{last?.question}</span>
      <span className="mt-0.5 line-clamp-2 text-body text-ink-3">{gist(last?.answer ?? "")}</span>
      <span className="mt-1 flex items-center gap-1.5 text-caption text-ink-3 tabular-nums">
        <span className="font-mono">
          {basename(t.path)}:{t.start === t.end ? t.start : `${t.start}–${t.end}`}
        </span>
        {t.turns.length > 1 ? <span>· {t.turns.length} questions</span> : null}
        {t.outdated ? <span className="text-orange">· lines changed since</span> : null}
      </span>
    </button>
  );
}
