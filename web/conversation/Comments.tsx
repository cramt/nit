import { Tabs } from "@base-ui/react/tabs";
import { lazy, type ReactNode, Suspense, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Note, OutcomeChip } from "../ai/AgentPanel";
import { disposableTimeout, retryEachFrame, runWhenIdle, scheduleAtNextFrame } from "../base/async";
import { IAgentService } from "../platform/agentService";
import { IDraftsService } from "../platform/draftsService";
import { IJobService } from "../platform/jobService";
import { INavigationService } from "../platform/navigationService";
import { canPostNow, IReviewPostService, isPosting, onPullRequest } from "../platform/reviewPostService";
import { setState, useStore } from "../platform/state";
import { ISuggestionService } from "../platform/suggestionService";
import type { Draft, Proposal, Reply } from "../platform/types";
import { useService } from "../platform/useService";
import { Button, ButtonKey } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { IconButton } from "../ui/IconButton";
import {
  ArrowUpRight,
  Bold,
  Book,
  ChatBubble,
  Check,
  CheckCircle,
  Code,
  EditPencil,
  InfoCircle,
  Italic,
  Link,
  List,
  NavArrowRight,
  NumberedListLeft,
  Page,
  Quote,
  Send,
  Sparks,
  TaskList,
  TextSize,
  Trash,
  WarningCircle,
  WarningTriangle,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { basename } from "../ui/paths";
import { Tooltip } from "../ui/Tooltip";
import { Waiting } from "../ui/Working";
import { earlierOf } from "./earlier";
import { gist } from "./gist";
import {
  Mark,
  MESSAGE_WIDTH,
  Message,
  MessageCard,
  MessageFoot,
  MessageLine,
  MessageSlot,
  ReplyFrame,
} from "./Message";
import {
  applyEdit,
  continueList,
  type Edit,
  formatAsCode,
  insertLink,
  pasteLink,
  prefixLines,
  type TextSelection,
  toggleTask,
  wrapSelection,
} from "./markdown-edit";
import { splitLabel } from "./review";
import { SuggestionDiff } from "./SuggestionDiff";

/** Pierre mounts what it draws a frame or two late: focusing it is tried this many frames. */
const FOCUS_TRIES = 20;

// The Markdown parser is the heaviest piece of the UI: it loads once the page is idle, after the
// diff has painted, so the first comment or hover card doesn't open as raw text and then redraw.
const loadMarkdown = () => import("./Markdown");
const LazyMarkdown = lazy(() => loadMarkdown().then((m) => ({ default: m.Markdown })));
if (typeof window !== "undefined") runWhenIdle(() => void loadMarkdown());
export function Markdown(props: {
  source: string;
  path?: string;
  onToggleTask?: (index: number) => void;
  /** The lines a ```suggestion block replaces, to draw it as a diff. */
  suggestionBase?: string[] | null;
  /** Given, a place named in code (`src/pay.ts:13`) is a short link that goes there. */
  onPlace?: (path: string, line: number) => void;
  /** Draw nothing until the parser is in, instead of the source as written (a hover card). */
  quiet?: boolean;
}) {
  const { quiet, ...rest } = props;
  return (
    <Suspense fallback={quiet ? null : <p className="md whitespace-pre-wrap">{props.source}</p>}>
      <LazyMarkdown {...rest} />
    </Suspense>
  );
}

const labelTone: Record<string, string> = {
  blocking: "bg-red-tint text-red-ink",
  issue: "bg-red-tint text-red-ink",
  question: "bg-accent-tint text-accent-ink",
  suggestion: "bg-green-tint text-green-ink",
  praise: "bg-green-tint text-green-ink",
  nit: "bg-selected text-ink-2",
  thought: "bg-selected text-ink-2",
};

const where = (d: Draft) =>
  d.replyTo ? "Reply" : d.start === 0 ? "File" : d.start === d.end ? `Line ${d.end}` : `Lines ${d.start}–${d.end}`;

const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: "auto", style: "narrow" });
export function ago(ms: number) {
  const s = Math.round((ms - Date.now()) / 1000);
  if (s > -45) return "just now";
  if (s > -3600) return rtf.format(Math.round(s / 60), "minute");
  if (s > -86400) return rtf.format(Math.round(s / 3600), "hour");
  return rtf.format(Math.round(s / 86400), "day");
}

export const useOnPullRequest = () => useStore(onPullRequest);
export const useCanPostNow = () => useStore(canPostNow);

export function DraftAnnotation({ id }: { id: string }) {
  return (
    <MessageSlot>
      <DraftView id={id} />
    </MessageSlot>
  );
}

/** A draft as its composer (while editing) or its card. Also used inside thread cards for replies. */
export function DraftView({ id, bare = false }: { id: string; bare?: boolean }) {
  const draft = useStore((s) => s.drafts.find((d) => d.id === id));
  const editing = useStore((s) => s.editing === id);
  const focused = useStore((s) => s.focused === id);
  if (!draft) return null;
  return editing ? <Composer draft={draft} /> : <Card draft={draft} focused={focused} bare={bare} />;
}

/** The box grows with its text in CSS (field-sizing); this measures it only where the browser has no field-sizing. */
function useAutoGrow(ref: React.RefObject<HTMLTextAreaElement | null>, value: string) {
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-measures whenever the text changes
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || CSS.supports("field-sizing", "content")) return;
    el.style.height = "0px";
    el.style.height = `${el.scrollHeight}px`;
  }, [ref, value]);
}

type Tool = { label: string; keys?: string; icon: React.ReactNode; run: (s: TextSelection) => Edit };
const TOOLS: Tool[][] = [
  [
    { label: "Heading", icon: <TextSize />, run: (s) => prefixLines(s, "### ") },
    { label: "Bold", keys: "Mod+b", icon: <Bold />, run: (s) => wrapSelection(s, "**") },
    { label: "Italic", keys: "Mod+i", icon: <Italic />, run: (s) => wrapSelection(s, "_") },
  ],
  [
    { label: "Quote", keys: "Mod+Shift+.", icon: <Quote />, run: (s) => prefixLines(s, "> ") },
    { label: "Code", keys: "Mod+e", icon: <Code />, run: formatAsCode },
    { label: "Link", keys: "Mod+k", icon: <Link />, run: (s) => insertLink(s) },
  ],
  [
    { label: "Bulleted list", keys: "Mod+Shift+8", icon: <List />, run: (s) => prefixLines(s, "- ") },
    {
      label: "Numbered list",
      keys: "Mod+Shift+7",
      icon: <NumberedListLeft />,
      run: (s) => prefixLines(s, (i) => `${i + 1}. `),
    },
    { label: "Task list", icon: <TaskList />, run: (s) => prefixLines(s, "- [ ] ") },
  ],
];

/** GitHub's comment shortcuts, matched on the physical key so ⇧ doesn't change the character. */
function shortcut(e: React.KeyboardEvent): ((s: TextSelection) => Edit) | null {
  if (!(e.metaKey || e.ctrlKey) || e.altKey) return null;
  const k = e.key.toLowerCase();
  if (!e.shiftKey) {
    if (k === "b") return (s) => wrapSelection(s, "**");
    if (k === "i") return (s) => wrapSelection(s, "_");
    if (k === "e") return formatAsCode;
    if (k === "k") return (s) => insertLink(s);
    return null;
  }
  if (e.code === "Period") return (s) => prefixLines(s, "> ");
  if (e.code === "Digit8") return (s) => prefixLines(s, "- ");
  if (e.code === "Digit7") return (s) => prefixLines(s, (i) => `${i + 1}. `);
  return null;
}

/** How long the composer's footer says why a key did nothing there. */
const HINT_MS = 3000;

function Composer({ draft }: { draft: Draft }) {
  const suggestions = useService(ISuggestionService);
  const draftsService = useService(IDraftsService);
  const bodyRef = useRef<HTMLTextAreaElement>(null);
  const saving = useStore((s) => s.saving[draft.id]);
  const [preview, setPreview] = useState(false);
  const post = useService(IReviewPostService);
  const onPr = useOnPullRequest();
  const canPostNow = useCanPostNow();
  const posting = useStore(isPosting);
  useAutoGrow(bodyRef, draft.body);
  const canSuggest = draft.side === "additions" && draft.start > 0;
  // A key that can't act here says why in the footer, for a moment (a new object each press).
  const [hint, setHint] = useState<{ text: string } | null>(null);
  useEffect(() => {
    if (!hint) return;
    const clearing = disposableTimeout(() => setHint(null), HINT_MS);
    return () => clearing.dispose();
  }, [hint]);

  // Pierre mounts annotations a frame or two after React renders them; keep trying until focus lands.
  useEffect(() => {
    let tries = 0;
    const focusing = retryEachFrame(() => {
      const el = bodyRef.current;
      if (!el) return true;
      el.focus({ preventScroll: true });
      const isDone = document.activeElement === el || tries++ >= FOCUS_TRIES;
      if (isDone) el.setSelectionRange(el.value.length, el.value.length);
      return isDone;
    }, FOCUS_TRIES);
    return () => focusing.dispose();
  }, []);

  const edit = (run: (s: TextSelection) => Edit) => {
    const el = bodyRef.current;
    if (!el) return;
    if (preview) setPreview(false);
    scheduleAtNextFrame(() => applyEdit(el, run({ value: el.value, start: el.selectionStart, end: el.selectionEnd })));
  };

  // A suggestion is typed into the diff itself (suggest.ts), not into a box here.
  const editSuggestion = () => {
    if (canSuggest) void suggestions.startSuggestion(draft.id);
    else setHint({ text: draft.start === 0 ? "No suggestion on a file comment" : "No suggestion on removed lines" });
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const mod = e.metaKey || e.ctrlKey;
    if (canPostNow && mod && e.altKey && e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      // The Comment now button waits while another post is on its way: so does its key.
      if (posting) setHint({ text: "Another post is on its way" });
      else void post.commentNow(draft.id);
      return;
    }
    if (e.key === "Escape" || (mod && e.key === "Enter")) {
      e.preventDefault();
      e.stopPropagation();
      draftsService.finishEditing(e.key === "Enter");
      return;
    }
    if (mod && e.shiftKey && e.key.toLowerCase() === "p") {
      e.preventDefault();
      setPreview((p) => !p);
      return;
    }
    if (mod && e.shiftKey && e.key.toLowerCase() === "s") {
      e.preventDefault();
      editSuggestion();
      return;
    }
    if (e.target !== bodyRef.current) return;
    const run = shortcut(e);
    if (run) {
      e.preventDefault();
      edit(run);
      return;
    }
    if (e.key === "Enter" && !e.shiftKey && !mod && !e.nativeEvent.isComposing) {
      const el = bodyRef.current;
      if (!el) return;
      const next = continueList({ value: el.value, start: el.selectionStart, end: el.selectionEnd });
      if (next) {
        e.preventDefault();
        applyEdit(el, next);
      }
    }
  };

  const onPaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const el = e.currentTarget;
    const next = pasteLink(
      { value: el.value, start: el.selectionStart, end: el.selectionEnd },
      e.clipboardData.getData("text/plain"),
    );
    if (next) {
      e.preventDefault();
      applyEdit(el, next);
    }
  };

  const hasContent = draft.body.trim() !== "" || draft.suggestion !== null;

  return (
    <fieldset
      aria-label="Comment draft"
      data-md-editor
      onKeyDown={onKeyDown}
      className={`@container/composer min-w-0 ${MESSAGE_WIDTH} overflow-hidden rounded-card bg-surface shadow-raised transition duration-150 focus-within:shadow-focus-card`}
    >
      <div className="flex h-9 items-center gap-2 px-2 shadow-hairline-b">
        <Tabs.Root value={preview ? "preview" : "write"} onValueChange={(v) => setPreview(v === "preview")}>
          <Tabs.List aria-label="Editor mode" className="flex shrink-0 items-center gap-0.5">
            {(["write", "preview"] as const).map((t) => (
              <Tabs.Tab
                key={t}
                value={t}
                className="h-6 rounded-chip px-2 text-caption font-medium text-ink-3 capitalize transition-colors hover:text-ink data-active:bg-selected data-active:text-ink"
              >
                {t}
              </Tabs.Tab>
            ))}
          </Tabs.List>
        </Tabs.Root>
        <span className="min-w-0 truncate text-caption text-ink-3">{where(draft)}</span>
        {/* The box can be 390px wide beside a split diff: the last tools give way first, and their keys still work. */}
        <div className={`ml-auto flex shrink-0 items-center ${preview ? "invisible" : ""}`}>
          {TOOLS.map((group, gi) => (
            <div
              key={group[0].label}
              className={`flex items-center ${gi ? "ml-1 pl-1 inset-shadow-hairline-l" : ""} ${gi > 1 ? "@max-[28rem]/composer:hidden" : ""} ${gi === 1 ? "@max-[20rem]/composer:hidden" : ""}`}
            >
              {group.map((t) => (
                <IconButton
                  key={t.label}
                  label={t.label}
                  keys={t.keys}
                  side="top"
                  size="sm"
                  onClick={() => edit(t.run)}
                  tabIndex={-1}
                >
                  {t.icon}
                </IconButton>
              ))}
            </div>
          ))}
        </div>
      </div>
      {preview ? (
        <div className="min-h-[76px] px-3 py-2.5">
          {draft.body.trim() ? <Markdown source={draft.body} /> : <p className="text-ink-3">Nothing to preview.</p>}
          {draft.suggestion !== null ? (
            <SuggestionDiff before={draft.anchor} after={draft.suggestion.split("\n")} />
          ) : null}
        </div>
      ) : (
        <>
          <textarea
            ref={bodyRef}
            value={draft.body}
            onChange={(e) => draftsService.updateDraft(draft.id, { body: e.target.value })}
            onPaste={onPaste}
            placeholder="Leave a comment. Markdown works. Start with nit:, question: or blocking: to label it."
            aria-label="Comment"
            rows={3}
            className="block max-h-[50vh] min-h-[76px] w-full resize-none bg-transparent px-3 py-2.5 text-reading text-ink outline-none [field-sizing:content] placeholder:text-ink-3"
          />
          {draft.suggestion !== null ? (
            <div className="mx-3 mb-3">
              <SuggestionDiff before={draft.anchor} after={draft.suggestion.split("\n")} />
              <div className="mt-1.5 flex items-center gap-1">
                <Button tone="ghost" size="sm" onClick={editSuggestion}>
                  <EditPencil width={14} height={14} /> Edit in diff
                </Button>
                <Button
                  tone="ghost"
                  size="sm"
                  className="hover:text-red"
                  onClick={() => draftsService.updateDraft(draft.id, { suggestion: null })}
                >
                  Remove
                </Button>
              </div>
            </div>
          ) : null}
        </>
      )}
      <div className="flex h-9 items-center gap-3 bg-inset pr-2 pl-3 text-caption whitespace-nowrap text-ink-3 shadow-hairline-t">
        {hint ? <output className="min-w-0 truncate text-ink-2">{hint.text}</output> : null}
        {hint ? null : canSuggest ? (
          <button
            type="button"
            onClick={editSuggestion}
            className="flex min-w-0 items-center gap-1.5 transition-colors hover:text-ink"
          >
            <Kbd k="Mod+Shift+s" quiet />
            <span className="truncate">{draft.suggestion === null ? "Suggest a change" : "Edit suggestion"}</span>
          </button>
        ) : null}
        {/* Two buttons need the room: the tabs above switch to the preview too. */}
        {hint ? null : (
          <span
            className={`flex items-center gap-1.5 ${canPostNow ? "@max-[46rem]/composer:hidden" : "@max-[32rem]/composer:hidden"}`}
          >
            <Kbd k="Mod+Shift+p" quiet /> {preview ? "Write" : "Preview"}
          </span>
        )}
        <SaveState state={saving} hasContent={hasContent} />
        <Button tone="ghost" onClick={() => draftsService.discardEditing(draft.id)} size="sm">
          {hasContent && !draft.proposal ? "Discard" : "Cancel"}
        </Button>
        {onPr ? (
          <>
            {canPostNow ? (
              <Tooltip
                label={posting ? "Another post is on its way" : "Post this comment on its own, now"}
                keys="Alt+Mod+Enter"
                side="top"
              >
                <Button
                  tone="secondary"
                  disabled={!hasContent || posting}
                  explained={posting}
                  onClick={() => post.commentNow(draft.id)}
                  size="sm"
                >
                  Comment now{" "}
                  <span className="@max-[40rem]/composer:hidden">
                    <ButtonKey>⌥⌘↵</ButtonKey>
                  </span>
                </Button>
              </Tooltip>
            ) : null}
            <Tooltip
              label={
                canPostNow
                  ? "Keep it pending: it posts when you submit your review"
                  : "Keep it pending: it posts with your review, once nit is signed in to GitHub"
              }
              keys="Mod+Enter"
              side="top"
            >
              <Button tone="primary" onClick={() => draftsService.finishEditing(true)} size="sm">
                Add to review <ButtonKey tone="primary">⌘↵</ButtonKey>
              </Button>
            </Tooltip>
          </>
        ) : (
          <Button tone="primary" onClick={() => draftsService.finishEditing(true)} size="sm">
            Done <ButtonKey tone="primary">⌘↵</ButtonKey>
          </Button>
        )}
      </div>
    </fieldset>
  );
}

function SaveState({ state, hasContent }: { state?: "saving" | "error"; hasContent: boolean }) {
  if (state === "error")
    return (
      <output className="ml-auto flex shrink-0 items-center gap-1 text-red">
        <WarningCircle width={14} height={14} /> Not saved, retrying
      </output>
    );
  if (!hasContent) return <span className="ml-auto" />;
  return (
    <output className="ml-auto flex shrink-0 items-center gap-1">
      {state === "saving" ? (
        "Saving…"
      ) : (
        <>
          <Check width={14} height={14} /> Saved
        </>
      )}
    </output>
  );
}

/** How long the cards around one that was gone to take to find their heights. */
const SETTLES_MS = 80;

/**
 * Brings a card into view by scrolling up or down only. scrollIntoView also slides a diff with
 * long lines sideways to fit the card, which cuts the start of every line of code.
 */
function revealVertically(el: HTMLElement) {
  const kept: [Element, number][] = [];
  let node: Node | null = el;
  while (node) {
    if (node instanceof Element && node.scrollWidth > node.clientWidth) kept.push([node, node.scrollLeft]);
    // Up through the slot the diff draws it in, and out of its shadow root.
    node =
      (node instanceof Element && node.assignedSlot) ||
      node.parentNode ||
      (node instanceof ShadowRoot ? node.host : null);
  }
  el.scrollIntoView({ block: "nearest" });
  for (const [scroller, left] of kept) scroller.scrollLeft = left;
}

function Card({ draft, focused, bare = false }: { draft: Draft; focused: boolean; bare?: boolean }) {
  const shown = useStore((s) => (s.shown?.id === draft.id ? s.shown : null));
  const draftsService = useService(IDraftsService);
  const ref = useRef<HTMLElement>(null);
  const proposal = draft.proposal ?? null;
  const { label, rest } = splitLabel(draft.body);
  const onPr = useOnPullRequest();
  const canPostNow = useCanPostNow();
  const post = useService(IReviewPostService);
  const navigation = useService(INavigationService);
  const jobs = useService(IJobService);
  // What a finding rests on is there to check one you doubt, not to read every time.
  const [why, setWhy] = useState(false);
  const sending = useStore((s) => s.postNow[draft.id]);
  // One post at a time: while the review or another comment is on its way, this one waits.
  const posting = useStore(isPosting);
  // biome-ignore lint/correctness/useExhaustiveDependencies: gone to again, it comes up again
  useEffect(() => {
    if (!focused || !ref.current) return;
    revealVertically(ref.current);
    // A thread unfolding around it takes its room a frame or two later.
    const settled = disposableTimeout(() => ref.current && revealVertically(ref.current), SETTLES_MS);
    return () => settled.dispose();
  }, [focused, shown]);

  if (proposal?.dismissed) return <DismissedFinding draft={draft} proposal={proposal} />;
  const openPlace = (path: string, line: number) => navigation.openLocation({ path, line });
  const lines = draft.replyTo || draft.start === draft.end ? null : where(draft);
  const state = proposal
    ? lines
    : [
        sending === "posting" ? "Posting…" : onPr ? "Pending" : "Draft",
        draft.start === 0 && !draft.replyTo ? "File" : lines,
      ]
        .filter(Boolean)
        .join(" · ");
  const frame = {
    ref,
    focused,
    onClick: () => setState({ focused: draft.id }),
    onDoubleClick: () => draftsService.editDraft(draft.id),
  };
  const message = (
    <Message
      mark={proposal ? Mark.ai : Mark.you}
      name={proposal ? "AI" : "You"}
      state={state}
      // When a finding was made says nothing: the co-review's own line has it.
      time={proposal ? undefined : ago(draft.updatedAt)}
      chip={proposal?.severity === "important" ? <Chip tone="red">Important</Chip> : undefined}
      actions={
        proposal ? (
          // A finding's answers are always in reach: a yes, a no, and making it yours to change.
          <span className="flex items-center gap-0.5">
            {hasFacts(proposal, draft.body) ? (
              <IconButton
                label={why ? "Hide what it rests on" : "When it fails, and what AI read"}
                size="sm"
                aria-expanded={why}
                onClick={() => setWhy((w) => !w)}
              >
                <InfoCircle />
              </IconButton>
            ) : null}
            <IconButton
              label="Edit: changed, it becomes your comment"
              keys="e"
              size="sm"
              onClick={() => draftsService.editDraft(draft.id)}
            >
              <EditPencil />
            </IconButton>
          </span>
        ) : (
          <span
            className={`flex items-center gap-0.5 transition-opacity ${
              focused
                ? "opacity-100"
                : "opacity-0 group-hover/message:opacity-100 group-focus-within/message:opacity-100"
            }`}
          >
            {draft.suggestion !== null ? (
              <IconButton
                label="Apply suggestion"
                keys="a"
                size="sm"
                onClick={() => draftsService.applySuggestion(draft.id)}
              >
                <CheckCircle />
              </IconButton>
            ) : null}
            {canPostNow ? (
              <IconButton
                label={posting ? "Another post is on its way" : "Comment now, on its own"}
                keys="Alt+Mod+Enter"
                size="sm"
                disabled={posting}
                explained
                onClick={() => post.commentNow(draft.id)}
              >
                <Send />
              </IconButton>
            ) : null}
            <IconButton label="Edit" keys="e" size="sm" onClick={() => draftsService.editDraft(draft.id)}>
              <EditPencil />
            </IconButton>
            <IconButton
              label="Delete"
              keys="Backspace"
              tone="danger"
              size="sm"
              onClick={() => draftsService.removeDraft(draft.id)}
            >
              <Trash />
            </IconButton>
          </span>
        )
      }
    >
      {rest.trim() || label ? (
        <div>
          {/* The comment's kind opens its first line, as it does where it is written. */}
          {label ? (
            <span
              className={`float-left mt-0.5 mr-1.5 flex h-5 items-center rounded-chip px-1.5 text-micro font-medium ${labelTone[label]}`}
            >
              {label}
            </span>
          ) : null}
          <Markdown
            source={rest}
            suggestionBase={draft.anchor}
            onToggleTask={(i) => draftsService.updateDraft(draft.id, { body: toggleTask(draft.body, i) })}
            onPlace={openPlace}
          />
        </div>
      ) : null}
      {draft.suggestion !== null ? <SuggestionDiff before={draft.anchor} after={draft.suggestion.split("\n")} /> : null}
      {proposal ? (
        <>
          {why ? <ProposalFacts proposal={proposal} said={draft.body} /> : null}
          {/* How sure, then the answer, the yes last. */}
          <div className="mt-3 flex items-center gap-1.5">
            <Confidence verdict={proposal.verdict} />
            <span className="flex-1" />
            <Tooltip label="Dismiss: it stays here, folded" keys="Backspace">
              <Button tone="ghost" size="sm" onClick={() => draftsService.dismissFinding(draft.id)}>
                Dismiss
              </Button>
            </Tooltip>
            <Tooltip label="Accept: it becomes your comment" keys="y">
              <Button tone="secondary" size="sm" onClick={() => jobs.accept(draft.id)}>
                Accept
              </Button>
            </Tooltip>
          </div>
        </>
      ) : (
        <AgentOutcome id={draft.id} />
      )}
      {sending && sending !== "posting" ? <NotPosted id={draft.id} error={sending.error} /> : null}
    </Message>
  );
  return bare ? (
    <ReplyFrame {...frame}>{message}</ReplyFrame>
  ) : (
    <MessageCard {...frame} accent={!!proposal}>
      {message}
      {proposal || draft.replyTo ? null : <AgentThread draft={draft} />}
    </MessageCard>
  );
}

/**
 * Your coding agent's side of a comment (`nit mcp`'s comments and reply): its answers and yours,
 * as the thread's next messages, then what to do with it. Resolved, the comment goes.
 */
function AgentThread({ draft }: { draft: Draft }) {
  const draftsService = useService(IDraftsService);
  const working = useStore((s) => s.desk.working.includes(draft.id));
  const listening = useStore((s) => s.desk.listening);
  const answering = useStore((s) => s.answering === draft.id);
  const [open, setOpen] = useState(false);
  const replies = draft.replies ?? [];
  if (!replies.length && !working) return null;
  const earlier = earlierOf(replies);
  const answered = replies.at(-1)?.from === "agent";
  return (
    <>
      {earlier.length ? <Earlier replies={earlier} open={open} onToggle={() => setOpen((o) => !o)} /> : null}
      {replies.map((r, at) =>
        at < earlier.length && !open ? null : (
          // biome-ignore lint/suspicious/noArrayIndexKey: replies are only added to, never moved
          <AgentReply key={at} id={draft.id} reply={r} at={at} />
        ),
      )}
      {working ? (
        <div className="flex h-10 items-center gap-2.5 px-3 text-caption">
          {Mark.ai}
          <span className="font-medium text-ink">Agent</span>
          <Waiting className="text-ink-3">Working on it</Waiting>
        </div>
      ) : null}
      {answering ? (
        <AnswerBox id={draft.id} />
      ) : (
        // Resolve is here even mid-work: an agent that stopped never leaves a comment stuck.
        <MessageFoot>
          <Tooltip label="Resolve: the comment goes" keys="x">
            <Button tone="ghost" onClick={() => draftsService.removeDraft(draft.id, true)}>
              <CheckCircle width={14} height={14} /> Resolve
            </Button>
          </Tooltip>
          {answered ? (
            <Tooltip label="Reply: it goes back to your agent" keys="r">
              <Button tone="ghost" onClick={() => setState({ answering: draft.id, focused: draft.id })}>
                <ChatBubble width={14} height={14} /> Reply
              </Button>
            </Tooltip>
          ) : null}
          {listening || !replies.length ? null : (
            <Tooltip label="Your agent sees this when it next asks nit for comments">
              <span className="ml-auto px-1.5 text-caption text-ink-3">Agent not listening</span>
            </Tooltip>
          )}
        </MessageFoot>
      )}
    </>
  );
}

/** The messages between your comment and the last exchange, folded: one line, with your agent's latest answer in them. */
function Earlier({ replies, open, onToggle }: { replies: Reply[]; open: boolean; onToggle: () => void }) {
  const latest = replies.findLast((r) => r.from === "agent") ?? replies[replies.length - 1];
  return (
    <button
      type="button"
      aria-expanded={open}
      onClick={(e) => {
        e.stopPropagation(); // the card in focus scrolls to fit: opened, you read on from this line
        onToggle();
      }}
      className="flex h-8 w-full items-center gap-2.5 px-3 text-left text-caption text-ink-3 transition-colors hover:bg-hover hover:text-ink-2"
    >
      <span className="flex size-5 shrink-0 items-center justify-center">
        <NavArrowRight width={12} height={12} className={`transition-transform ${open ? "rotate-90" : ""}`} />
      </span>
      <span className="shrink-0 font-medium text-ink-2 tabular-nums">{replies.length} earlier</span>
      {open ? null : <span className="min-w-0 truncate">{gist(latest.body)}</span>}
    </button>
  );
}

function AgentReply({ id, reply, at }: { id: string; reply: Reply; at: number }) {
  const agentService = useService(IAgentService);
  const files = reply.files ?? [];
  const agent = reply.from === "agent";
  const shown = files.slice(0, 2).map((f) => basename(f.path));
  return (
    <Message
      mark={agent ? Mark.ai : Mark.you}
      name={agent ? "Agent" : "You"}
      time={ago(reply.at)}
      chip={agent && files.length ? <Chip tone="green">Changed</Chip> : undefined}
    >
      <Markdown source={reply.body} />
      {agent && files.length && reply.after ? (
        <button
          type="button"
          onClick={() => agentService.showAnswers([{ id, at }])}
          className="mt-2 flex h-7 max-w-full items-center gap-1.5 rounded-control bg-inset px-2 text-caption text-ink-2 inset-ring inset-ring-line transition-colors hover:bg-hover hover:text-ink"
        >
          <Page width={14} height={14} className="shrink-0 text-ink-3" />
          <span className="min-w-0 truncate font-mono">
            {shown.join(", ")}
            {files.length > shown.length ? ` +${files.length - shown.length}` : ""}
          </span>
          <span className="shrink-0 text-ink-3">· Show what changed</span>
        </button>
      ) : null}
    </Message>
  );
}

/** Your answer to your agent, in the comment's foot: ⌘Enter sends it, Esc puts it away. */
function AnswerBox({ id }: { id: string }) {
  const draftsService = useService(IDraftsService);
  const [text, setText] = useState("");
  const [why, setWhy] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  const ref = useRef<HTMLTextAreaElement>(null);
  useAutoGrow(ref, text);
  const close = () => setState({ answering: null });
  const send = async () => {
    if (!text.trim() || sending) return;
    setSending(true);
    setWhy(null);
    // Sent, the box closes; not, it keeps your words and says why.
    const failed = await draftsService.answerAgent(id, text).then(
      () => null,
      (e: unknown) => (e instanceof Error ? e.message : String(e)),
    );
    setSending(false);
    if (failed) setWhy(`Didn't send: ${failed}`);
  };
  return (
    <div className="bg-inset shadow-hairline-t">
      <textarea
        ref={ref}
        // biome-ignore lint/a11y/noAutofocus: opened by Reply, to write in
        autoFocus
        value={text}
        rows={2}
        aria-label="Reply to your agent"
        placeholder="Reply to your agent"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Escape") close();
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void send();
        }}
        className="block w-full resize-none bg-transparent px-3 pt-2.5 text-body text-ink outline-none placeholder:text-ink-3"
      />
      <div className="flex min-h-9 items-center gap-1 px-2 py-1">
        {why ? <span className="min-w-0 truncate px-1 text-caption text-red-ink">{why}</span> : null}
        <span className="ml-auto flex items-center gap-1">
          <Button tone="ghost" onClick={close}>
            Cancel <ButtonKey>Esc</ButtonKey>
          </Button>
          <Button tone="primary" disabled={!text.trim() || sending} onClick={() => void send()}>
            Send <ButtonKey tone="primary">⌘↵</ButtonKey>
          </Button>
        </span>
      </div>
    </div>
  );
}

function NotPosted({ id, error }: { id: string; error: string }) {
  const post = useService(IReviewPostService);
  // A sign-in is offered only where one is missing; anything else (GitHub not answering, a line
  // it won't take) is tried again.
  const signedOut = useStore((s) => s.github?.status === "unavailable" && !!s.github.signedOut);
  const posting = useStore(isPosting);
  return (
    <div className="mt-2 flex items-start gap-2 rounded-control bg-red-tint px-2.5 py-2 text-body">
      <WarningCircle width={14} height={14} className="mt-0.5 shrink-0 text-red-ink" />
      <span className="min-w-0 flex-1 leading-snug text-ink-2">
        <span className="font-medium text-ink">Not posted.</span> {error}
      </span>
      {signedOut ? (
        <Button
          tone="ghost"
          size="sm"
          className="-my-0.5"
          onClick={() => setState({ settingsOpen: true, settingsSection: "github" })}
        >
          Sign in
        </Button>
      ) : (
        <Tooltip
          label={posting ? "Another post is on its way" : "It stays pending, and posts with your review too"}
          side="top"
        >
          <Button
            tone="ghost"
            size="sm"
            className="-my-0.5"
            disabled={posting}
            explained
            onClick={() => post.commentNow(id)}
          >
            Retry
          </Button>
        </Tooltip>
      )}
    </div>
  );
}

/** Why Claude raised it (the trigger, what it read, the rule), and the reviewer's decision. */
/**
 * A finding you dismissed: folded where it was, as a resolved thread is on GitHub. A click
 * reads it again, and Restore puts it back among the ones that wait.
 */
function DismissedFinding({ draft, proposal }: { draft: Draft; proposal: Proposal }) {
  const draftsService = useService(IDraftsService);
  const navigation = useService(INavigationService);
  const [open, setOpen] = useState(false);
  const { rest } = splitLabel(draft.body);
  return (
    <MessageLine
      mark={<Sparks />}
      label="Dismissed finding"
      text={<Note text={rest.trim().split("\n")[0] ?? ""} />}
      open={open}
      onToggle={() => setOpen((o) => !o)}
      trailing={
        <Button tone="ghost" size="sm" className="-mr-1" onClick={() => draftsService.restoreFinding(draft.id)}>
          Restore
        </Button>
      }
    >
      <Markdown
        source={rest}
        suggestionBase={draft.anchor}
        onPlace={(path, line) => navigation.openLocation({ path, line })}
      />
      {draft.suggestion !== null ? <SuggestionDiff before={draft.anchor} after={draft.suggestion.split("\n")} /> : null}
      <ProposalFacts proposal={proposal} said={draft.body} />
    </MessageLine>
  );
}

/** The places a finding rests on that its own words don't already link to. */
const alsoRead = (proposal: Proposal, said: string) => proposal.evidence.filter((e) => !said.includes(e));

/** Whether a finding has anything to show behind its "why": a trigger, a rule, or a place its words don't name. */
const hasFacts = (proposal: Proposal, said: string) =>
  !!proposal.trigger || !!proposal.guideline || alsoRead(proposal, said).length > 0;

/**
 * What a finding rests on, in a line or two: when it fails, the places AI read that its words
 * don't already link to, and the rule it cites. A place the words name is a link there, so it
 * isn't listed again.
 */
function ProposalFacts({ proposal, said }: { proposal: Proposal; said: string }) {
  const navigation = useService(INavigationService);
  const also = alsoRead(proposal, said);
  if (!hasFacts(proposal, said)) return null;
  const open = (path: string, line: number) => navigation.openLocation({ path, line });
  // Each thing the finding rests on, with where it came from.
  return (
    <div className="mt-2 space-y-1.5">
      {proposal.trigger || also.length ? (
        <ContextCard icon={<WarningTriangle />} title="When it fails">
          {proposal.trigger ? <Note text={proposal.trigger} /> : null}
          {also.length ? (
            <span className="mt-1.5 flex flex-wrap gap-1">
              {also.map((e) => {
                const m = /^(.+?):(\d+)/.exec(e);
                return m ? (
                  <SourceChip key={e} title={e} onOpen={() => open(m[1], Number(m[2]))}>
                    {m[1].split("/").pop()}:{m[2]}
                  </SourceChip>
                ) : null;
              })}
            </span>
          ) : null}
        </ContextCard>
      ) : null}
      {proposal.guideline ? (
        <ContextCard icon={<Book />} title="Guideline">
          <span className="text-ink-2">{proposal.guideline.quote}</span>
          <span className="mt-1.5 flex">
            <SourceChip title={proposal.guideline.file}>{proposal.guideline.file.split("/").pop()}</SourceChip>
          </span>
        </ContextCard>
      ) : null}
    </div>
  );
}

/** One thing a finding rests on: what it is, then the text, then where it came from. */
function ContextCard({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
  return (
    <div className="rounded-control bg-inset px-2.5 py-2 text-caption leading-snug text-ink-3 inset-ring inset-ring-line">
      <span className="mb-1 flex items-center gap-1.5 font-medium text-ink-2 [&_svg]:size-3.5">
        {icon}
        {title}
      </span>
      {children}
    </div>
  );
}

/** A file a finding read, as a chip that opens it there. */
function SourceChip({ title, onOpen, children }: { title: string; onOpen?: () => void; children: ReactNode }) {
  // A guideline's file is named, not opened: it is often outside the change.
  if (!onOpen)
    return (
      <span
        title={title}
        className="flex h-5 items-center gap-1 rounded-chip bg-selected px-1.5 font-mono text-micro text-ink-2"
      >
        <Book width={12} height={12} className="text-ink-3" />
        {children}
      </span>
    );
  return (
    <button
      type="button"
      title={title}
      onClick={(ev) => {
        ev.stopPropagation();
        onOpen();
      }}
      className="flex h-5 items-center gap-1 rounded-chip bg-selected px-1.5 font-mono text-micro text-ink-2 transition-colors hover:text-ink"
    >
      <Page width={12} height={12} className="text-ink-3" />
      {children}
      <ArrowUpRight width={12} height={12} className="text-ink-3" />
    </button>
  );
}

/**
 * How sure AI is: three bars for a finding it checked, two
 * for one resting on a thing it couldn't verify.
 */
function Confidence({ verdict }: { verdict: Proposal["verdict"] }) {
  const sure = verdict === "CONFIRMED";
  return (
    <Tooltip label={sure ? "AI checked what it rests on" : "Rests on one thing AI couldn't verify"}>
      <span className="flex h-6 items-center gap-1.5 text-caption text-ink-3">
        <span className="flex items-end gap-0.5" aria-hidden>
          {[0, 1, 2].map((i) => (
            <span
              key={i}
              className={`w-0.75 rounded-full ${["h-1.5", "h-2", "h-2.5"][i]} ${
                i < (sure ? 3 : 2) ? (sure ? "bg-green" : "bg-orange") : "bg-line-strong"
              }`}
            />
          ))}
        </span>
        {sure ? "Verified" : "Unverified"}
      </span>
    </Tooltip>
  );
}

/** What Claude did with this comment on its last pass, and a way to clear the comment. */
function AgentOutcome({ id }: { id: string }) {
  const draftsService = useService(IDraftsService);
  const outcome = useStore((s) =>
    s.agent && s.agent.state !== "undone" && s.agent.state !== "running"
      ? s.agent.outcomes.find((o) => o.id === id)
      : undefined,
  );
  if (!outcome) return null;
  return (
    <div className="mt-2 flex items-start gap-2 rounded-control bg-inset px-2.5 py-2 text-body inset-ring inset-ring-line">
      <OutcomeChip status={outcome.status} />
      <span className="min-w-0 flex-1 leading-snug text-ink-2">
        <Note text={outcome.note} />
      </span>
      <Button tone="ghost" size="sm" className="-my-0.5" onClick={() => draftsService.removeDraft(id)}>
        Resolve
      </Button>
    </div>
  );
}
