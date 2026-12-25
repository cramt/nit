import { useEffect, useState } from "react";
import { IDraftsService } from "../platform/draftsService";
import { IGitHubService } from "../platform/gitHubService";
import { IReviewService } from "../platform/reviewService";
import { getState, setState, useStore } from "../platform/state";
import type { Thread, ThreadComment } from "../platform/types";
import { useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { ChatBubble, CheckCircle, OpenNewWindow, Undo } from "../ui/icons";
import { Tooltip } from "../ui/Tooltip";
import { ago, DraftView, Markdown } from "./Comments";
import { gist } from "./gist";
import { Message, MessageCard, MessageFoot, MessageLine, MessageSlot } from "./Message";

function Avatar({ c, size = 20 }: { c: ThreadComment; size?: number }) {
  const [broken, setBroken] = useState(false);
  return c.avatar && !broken ? (
    <img
      src={c.avatar}
      alt=""
      width={size}
      height={size}
      onError={() => setBroken(true)}
      style={{ width: size, height: size }}
      className="shrink-0 self-start rounded-full bg-hover object-cover ring ring-line"
    />
  ) : (
    <span
      style={{ width: size, height: size }}
      className="flex shrink-0 items-center justify-center self-start rounded-full bg-selected text-micro font-medium text-ink-2 uppercase"
    >
      {c.author.slice(0, 1)}
    </span>
  );
}

/**
 * The lines a thread's ```suggestion replaces, read from the file as GitHub does, so it shows as
 * a diff. Only for a current thread on new-side lines (where GitHub allows suggestions); an
 * outdated thread's lines have moved on, so its suggestion shows on its own.
 */
function useSuggestionBase(thread: Thread | undefined) {
  const review = useService(IReviewService);
  const [base, setBase] = useState<string[] | null>(null);
  const wants =
    !!thread &&
    !thread.outdated &&
    thread.subject === "line" &&
    thread.line !== null &&
    thread.side === "additions" &&
    thread.comments.some((c) => c.body.includes("```suggestion"));
  const from = thread?.startLine ?? thread?.line ?? 0;
  const to = thread?.line ?? 0;
  const path = thread?.path;
  useEffect(() => {
    setBase(null);
    const file = wants ? getState().files.find((f) => f.name === path) : undefined;
    if (!file) return;
    let alive = true;
    review.getFileContents(file).then(
      (c) => alive && c.new !== null && setBase(c.new.split("\n").slice(from - 1, to)),
      () => {},
    );
    return () => {
      alive = false;
    };
  }, [wants, path, from, to, review.getFileContents]);
  return base;
}

/** A comment that arrived while the review was open, until its thread is looked at. */
const NewDot = () => (
  <Tooltip label="New since you opened the review">
    <span role="img" aria-label="new" className="size-1.5 shrink-0 rounded-full bg-accent" />
  </Tooltip>
);

function Comment({ c, suggestionBase, fresh }: { c: ThreadComment; suggestionBase: string[] | null; fresh: boolean }) {
  return (
    <Message
      mark={<Avatar c={c} />}
      name={c.author}
      time={
        <a href={c.url} target="_blank" rel="noreferrer noopener" className="hover:text-ink-2">
          {ago(Date.parse(c.createdAt))}
        </a>
      }
      chip={fresh ? <NewDot /> : undefined}
    >
      <Markdown source={c.body} suggestionBase={suggestionBase} />
    </Message>
  );
}

/** A review thread already on the pull request, shown under its line. */
export function ThreadAnnotation({ id }: { id: string }) {
  const gitHub = useService(IGitHubService);
  const thread = useStore((s) =>
    s.github?.status === "ready" ? s.github.threads.find((t) => t.id === id) : undefined,
  );
  const replyIds = useStore((s) =>
    s.drafts
      .filter((d) => d.replyTo === id)
      .map((d) => d.id)
      .join(","),
  );
  const atReply = useStore((s) => s.drafts.some((d) => d.replyTo === id && (d.id === s.editing || d.id === s.focused)));
  const focused = useStore((s) => s.focused === id);
  const fresh = useStore((s) => s.freshComments);
  const [open, setOpen] = useState<boolean | null>(null);
  // Reaching the thread by keys or a click is looking at it: its new comments stop being new.
  useEffect(() => {
    if (focused) gitHub.markThreadSeen(id);
  }, [focused, id, gitHub]);
  const suggestionBase = useSuggestionBase(thread);
  if (!thread) return null;
  // A reply you are writing, or went to, is never folded away with a resolved thread.
  const expanded = atReply || (open ?? !thread.resolved);
  const first = thread.comments[0];

  return (
    <MessageSlot>
      {expanded ? (
        <MessageCard
          aria-label={`Review thread by ${first?.author ?? "someone"}`}
          focused={focused}
          onClick={() => setState({ focused: thread.id })}
        >
          {thread.comments.map((c) => (
            <Comment key={c.id} c={c} suggestionBase={suggestionBase} fresh={fresh.has(c.id)} />
          ))}
          {/* Your replies, not yet posted, are the thread's next messages: no card inside the card. */}
          {replyIds ? replyIds.split(",").map((rid) => <DraftView key={rid} id={rid} bare />) : null}
          <ThreadActions thread={thread} onCollapse={thread.resolved ? () => setOpen(false) : undefined} />
        </MessageCard>
      ) : (
        <MessageLine
          mark={<CheckCircle className="text-green" />}
          label="Resolved"
          text={first ? `${first.author}: ${gist(first.body)}` : undefined}
          onClick={() => setOpen(true)}
          trailing={
            <span className="flex shrink-0 items-center gap-2 text-ink-3 tabular-nums">
              {thread.comments.some((c) => fresh.has(c.id)) ? <NewDot /> : null}
              {thread.comments.length}
            </span>
          }
        />
      )}
    </MessageSlot>
  );
}

function ThreadActions({ thread, onCollapse }: { thread: Thread; onCollapse?: () => void }) {
  const draftsService = useService(IDraftsService);
  const gitHub = useService(IGitHubService);
  const url = thread.comments[0]?.url;
  return (
    <MessageFoot>
      <Tooltip label="Reply: comment now, or add it to your review" keys="r">
        <Button tone="ghost" onClick={() => draftsService.startReply(thread.id)}>
          <ChatBubble width={14} height={14} /> Reply
        </Button>
      </Tooltip>
      <Tooltip label={thread.resolved ? "Reopen" : "Resolve"} keys="x">
        <Button tone="ghost" onClick={() => gitHub.setThreadResolved(thread.id, !thread.resolved)}>
          {thread.resolved ? <Undo width={14} height={14} /> : <CheckCircle width={14} height={14} />}
          {thread.resolved ? "Reopen" : "Resolve"}
        </Button>
      </Tooltip>
      {thread.outdated ? <Chip>Outdated</Chip> : null}
      <span className="ml-auto flex items-center gap-1">
        {onCollapse ? (
          <Button tone="ghost" onClick={onCollapse}>
            Collapse
          </Button>
        ) : null}
        {url ? (
          <a
            href={url}
            target="_blank"
            rel="noreferrer noopener"
            className="flex h-7 items-center gap-1.5 rounded-control px-2.5 text-caption text-ink-3 transition-colors hover:bg-hover hover:text-ink"
          >
            <OpenNewWindow width={14} height={14} /> GitHub
          </a>
        ) : null}
      </span>
    </MessageFoot>
  );
}
