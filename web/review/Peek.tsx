import { useEffect, useMemo, useRef, useState } from "react";
import { retryEachFrame } from "../base/async";
import { api } from "../platform/api";
import { ILookupService, signatureOf } from "../platform/lookupService";
import { INavigationService } from "../platform/navigationService";
import { useStore } from "../platform/state";
import type { Location, OutsideSource } from "../platform/types";
import { useService } from "../platform/useService";
import { Chip } from "../ui/Chip";
import { IconButton } from "../ui/IconButton";
import { CodeBracketsSquare, Search, Xmark } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { basename, dirname } from "../ui/paths";
import { Skeleton } from "../ui/Spinner";
import { Tooltip } from "../ui/Tooltip";
import { CodeBlock, langFor } from "./Code";

/** Pierre mounts what it draws a frame or two late: focusing it is tried this many frames. */
const FOCUS_TRIES = 20;

const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** The line's text with each whole-word use of `name` marked. */
function Marked({ text, name }: { text: string; name: string | null }) {
  if (!name) return <>{text}</>;
  const parts = text.split(new RegExp(`(?<![\\w$])(${escapeRe(name)})(?![\\w$])`));
  return (
    <>
      {parts.map((p, i) =>
        i % 2 ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: fragments of one line
          <span key={i} className="rounded-chip bg-accent-tint text-ink">
            {p}
          </span>
        ) : (
          p
        ),
      )}
    </>
  );
}

function LocationRow({
  loc,
  name,
  active,
  onPick,
  onSelect,
  showText,
}: {
  loc: Location;
  name: string | null;
  active: boolean;
  onPick: () => void;
  onSelect: () => void;
  showText: boolean;
}) {
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the peek container owns the keyboard (arrows + Enter)
    <div
      role="option"
      tabIndex={-1}
      aria-selected={active}
      // A click selects (and previews); Enter or a double-click opens. Hover changes nothing.
      onClick={onSelect}
      onDoubleClick={onPick}
      // In a narrow card (the half of a split diff) the row is two lines: where it is, then its text.
      className="flex min-h-7 cursor-default items-center gap-x-2.5 rounded-control px-2.5 hover:bg-hover aria-selected:bg-selected @max-[560px]/peek:flex-wrap @max-[560px]/peek:py-1"
    >
      <Where
        loc={loc}
        active={active}
        className={showText ? "max-w-[45%] @max-[560px]/peek:max-w-none @max-[560px]/peek:flex-1" : "flex-1"}
      />
      {showText ? (
        <span className="min-w-0 flex-1 truncate font-mono text-caption text-ink-2 @max-[560px]/peek:order-last @max-[560px]/peek:basis-full">
          <Marked text={loc.text} name={name} />
        </span>
      ) : null}
      {loc.kind ? <Chip>{loc.kind}</Chip> : null}
      {loc.inDiff ? (
        <span className="shrink-0 text-micro text-orange" title="This file is part of the review">
          in review
        </span>
      ) : null}
    </div>
  );
}

/**
 * A place's file and line; outside the review, its package and version in place of the folder.
 * It never draws past its own width: the folder gives way first (and goes in a narrow card), then
 * the file's name is cut short; the line number is always whole.
 */
function Where({ loc, active, className = "" }: { loc: Location; active: boolean; className?: string }) {
  const pkg = loc.outside?.package;
  return (
    <span className={`flex min-w-0 items-baseline gap-1.5 ${className}`}>
      <span className={`min-w-0 truncate ${active ? "text-ink" : "text-ink-2"}`}>{basename(loc.path)}</span>
      {loc.outside ? (
        <Tooltip label={`Outside this review, read-only: ${loc.path}`}>
          <span className="min-w-0 shrink-[999] truncate rounded-chip bg-hover px-1.5 font-mono text-micro text-ink-3">
            {pkg ? `${pkg}${loc.outside.version ? `@${loc.outside.version}` : ""}` : "outside"}
          </span>
        </Tooltip>
      ) : (
        <span className="min-w-0 shrink-[999] truncate text-caption text-ink-3 @max-[560px]/peek:hidden">
          {dirname(loc.path).replace(/\/$/, "")}
        </span>
      )}
      <span className="shrink-0 font-mono text-caption text-ink-3">:{loc.line}</span>
      {loc.removed && (
        <Tooltip label="Removed in this change: shown as the base had it, on the old side of its file">
          <span className="shrink-0 rounded-chip bg-hover px-1.5 text-micro text-ink-3">removed</span>
        </Tooltip>
      )}
    </span>
  );
}

/** An outside file's lines from a few above the definition on: the server sends 100 either side. */
function fromAbove(o: OutsideSource): { source: string; startLine: number } {
  const lines = (o.source ?? "").split("\n");
  const skip = Math.max(0, o.line - o.start - 4);
  return { source: lines.slice(skip).join("\n"), startLine: o.start + skip };
}

const TITLES = {
  definition: ["Definition", "Go to definition of…"],
  type: ["Type definition", "Go to the type of…"],
  implementations: ["Implementations", "Find implementations of…"],
  callers: ["Callers", "Find callers of…"],
  references: ["References", "Find references to…"],
} as const;

/** Who answered, as an indicator: the language server, or nit's reading of the syntax. */
function Answered({ source }: { source: "lsp" | "tree-sitter" | null }) {
  if (!source) return null;
  return (
    <Tooltip label={source === "lsp" ? "From the language server" : "From nit's reading of the syntax"}>
      <Chip>{source === "lsp" ? "LSP" : "Syntax"}</Chip>
    </Tooltip>
  );
}

export function PeekAnnotation() {
  const peek = useStore((s) => s.peek);
  if (!peek) return null;
  // Each lookup that lands starts afresh: on its first row, without text matches or more opened.
  return <PeekCard key={`${peek.kind}:${peek.status}:${peek.at.line}`} />;
}

function PeekCard() {
  const lookups = useService(ILookupService);
  const navigation = useService(INavigationService);
  const peek = useStore((s) => s.peek);
  const ref = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState(0);
  const [showText, setShowText] = useState(false);
  // More of an outside place's file, once asked for (Enter): read-only, by its id.
  const [more, setMore] = useState<{ id: number; source: OutsideSource } | null>(null);
  /** The result outside the repository whose file nit couldn't read when picked. */
  const [unread, setUnread] = useState<number | null>(null);

  // The flat list the keyboard walks: identifiers to pick, or locations.
  const items = useMemo(() => {
    if (!peek || peek.status !== "ready") return [];
    if (peek.kind === "pick") return peek.identifiers.map((i) => ({ id: `i:${i.name}`, name: i.name }));
    if (peek.kind === "references")
      return [...peek.untouched, ...peek.changed, ...(showText ? peek.text : [])].map((l) => ({
        id: `${l.path}:${l.line}:${l.col}`,
        loc: l,
      }));
    return peek.results.map((l) => ({ id: `${l.path}:${l.line}`, loc: l }));
  }, [peek, showText]);

  // Focus once it is drawn, so the keys walk it.
  useEffect(() => {
    let tries = 0;
    const focusing = retryEachFrame(() => {
      ref.current?.focus({ preventScroll: true });
      const isDone = document.activeElement === ref.current || tries++ >= FOCUS_TRIES;
      if (isDone) ref.current?.scrollIntoView({ block: "nearest" });
      return isDone;
    }, FOCUS_TRIES);
    return () => focusing.dispose();
  }, []);

  if (!peek) return null;

  const pick = (i: number) => {
    const it = items[i];
    if (!it) return;
    if ("name" in it && peek.kind === "pick") return void lookups.lookUp(peek.mode, { name: it.name });
    if (!("loc" in it) || !it.loc) return;
    const outside = it.loc.outside;
    if (!outside) return navigation.openLocation(it.loc);
    setUnread(null);
    void api.outside(outside.id).then(
      (source) => setMore({ id: outside.id, source }),
      () => setUnread(outside.id),
    );
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n") || (peek.kind === "pick" && e.key === "ArrowRight"))
      setActive((a) => Math.min(a + 1, items.length - 1));
    else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p") || (peek.kind === "pick" && e.key === "ArrowLeft"))
      setActive((a) => Math.max(a - 1, 0));
    else if (e.key === "Enter") pick(active);
    else if (e.key === "Escape") lookups.closePeek();
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  const title =
    peek.kind === "pick"
      ? TITLES[peek.mode][1]
      : peek.kind === "references"
        ? TITLES.references[0]
        : TITLES[peek.what][0];
  const name = peek.kind === "pick" ? null : peek.name;
  const icon = peek.kind === "references" ? <Search /> : <CodeBracketsSquare />;
  const selected = items[active] && "loc" in items[active] ? items[active].loc : undefined;
  const signature = peek.kind === "definition" ? (signatureOf(selected?.outside?.hover) ?? peek.signature) : null;
  const expanded = selected?.outside && more?.id === selected.outside.id ? more.source : null;

  return (
    <div className="px-3 py-1.5 font-sans">
      <section
        ref={ref}
        // biome-ignore lint/a11y/noNoninteractiveTabindex: the panel takes focus so arrows and Enter drive it
        tabIndex={0}
        aria-label={title}
        data-peek
        onKeyDown={onKeyDown}
        className="@container/peek max-w-[880px] overflow-hidden rounded-card bg-surface shadow-raised outline-none focus-visible:shadow-focus-card"
      >
        <header className="flex h-9 items-center gap-2 pr-1.5 pl-3 shadow-hairline-b">
          <span className="text-ink-3">{icon}</span>
          <span className="shrink-0 text-body font-medium text-ink">{title}</span>
          {signature ? (
            <Tooltip label={signature}>
              <code className="min-w-0 truncate rounded-chip bg-hover px-1.5 py-px font-mono text-caption text-ink">
                {signature}
              </code>
            </Tooltip>
          ) : name ? (
            <code className="min-w-0 truncate rounded-chip bg-hover px-1.5 py-px font-mono text-caption text-ink">
              {name}
            </code>
          ) : null}
          {peek.status === "ready" && peek.kind === "references" ? (
            <span className="text-caption text-ink-3 tabular-nums">
              {peek.untouched.length + peek.changed.length}
              {peek.truncated ? "+" : ""}
            </span>
          ) : null}
          <span className="ml-auto flex shrink-0 items-center gap-1">
            {peek.kind === "definition" && peek.status === "ready" ? <Answered source={peek.source} /> : null}
            <Kbd k="Esc" quiet />
            <IconButton label="Close" keys="Esc" onClick={() => lookups.closePeek()}>
              <Xmark />
            </IconButton>
          </span>
        </header>

        <div className="max-h-[420px] overflow-y-auto p-1.5">
          {peek.status === "loading" ? <Loading /> : null}
          {peek.status === "error" ? <p className="px-2.5 py-3 text-ink-3">{peek.error}</p> : null}

          {peek.status === "ready" && peek.kind === "pick" ? (
            <div className="flex flex-wrap gap-1.5 px-1.5 py-1.5">
              {peek.identifiers.map((it, i) => (
                <button
                  key={it.name}
                  type="button"
                  onClick={() => void lookups.lookUp(peek.mode, { name: it.name })}
                  className={`h-7 rounded-control px-2 font-mono text-body transition-colors ${
                    i === active ? "bg-accent-tint text-ink inset-ring inset-ring-accent" : "bg-hover text-ink-2"
                  }`}
                >
                  {it.name}
                </button>
              ))}
            </div>
          ) : null}

          {peek.status === "ready" && peek.kind === "definition" ? (
            peek.results.length ? (
              <>
                {peek.results.length > 1 ? (
                  <div role="listbox" aria-label="Definitions">
                    {peek.results.map((l, i) => (
                      <LocationRow
                        key={`${l.path}:${l.line}`}
                        loc={l}
                        name={name}
                        active={i === active}
                        onPick={() => pick(i)}
                        onSelect={() => setActive(i)}
                        showText={false}
                      />
                    ))}
                  </div>
                ) : (
                  <div className="flex h-7 items-center px-2.5 text-body">
                    <Where loc={peek.results[0]} active={false} />
                  </div>
                )}
                {expanded?.source ? (
                  <div className="md mt-1 max-h-[300px] overflow-y-auto px-1.5 pb-1.5">
                    <CodeBlock {...fromAbove(expanded)} lang={langFor(expanded.path)} />
                  </div>
                ) : selected?.snippet ? (
                  <div className="md mt-1 px-1.5 pb-1.5">
                    <CodeBlock
                      source={selected.snippet}
                      lang={langFor(selected.path)}
                      startLine={selected.snippetStart}
                    />
                  </div>
                ) : null}
              </>
            ) : (
              <p className="px-2.5 py-3 text-ink-3">
                {peek.note ??
                  (peek.what === "definition"
                    ? `No definition${name ? ` of ${name}` : ""} in this repository. It may come from a dependency.`
                    : peek.source === null
                      ? "This needs a language server: turn one on for this repository in the Outline."
                      : `None found${name ? ` for ${name}` : ""}.`)}
              </p>
            )
          ) : null}

          {peek.status === "ready" && peek.kind === "references" ? (
            peek.untouched.length + peek.changed.length + peek.text.length ? (
              <div role="listbox" aria-label="References">
                <Group
                  title="Not touched by this diff"
                  hint="Uses this review didn't change. Check they still work."
                  count={peek.untouched.length}
                />
                {peek.untouched.map((l, i) => (
                  <LocationRow
                    key={`${l.path}:${l.line}:${l.col}`}
                    loc={l}
                    name={name}
                    active={i === active}
                    onPick={() => pick(i)}
                    onSelect={() => setActive(i)}
                    showText
                  />
                ))}
                <Group title="Changed in this diff" count={peek.changed.length} />
                {peek.changed.map((l, j) => {
                  const i = peek.untouched.length + j;
                  return (
                    <LocationRow
                      key={`${l.path}:${l.line}:${l.col}`}
                      loc={l}
                      name={name}
                      active={i === active}
                      onPick={() => pick(i)}
                      onSelect={() => setActive(i)}
                      showText
                    />
                  );
                })}
                {peek.text.length ? (
                  <button
                    type="button"
                    onClick={() => setShowText((v) => !v)}
                    className="mt-1 flex h-7 w-full items-center gap-2 rounded-control px-2.5 text-left text-caption text-ink-3 transition-colors hover:text-ink"
                  >
                    <span className="font-medium">
                      {showText ? "Hide" : "Show"} {peek.text.length} text{" "}
                      {peek.text.length === 1 ? "match" : "matches"}
                    </span>
                    <span className="truncate">in files nit can't parse, so they may be comments</span>
                  </button>
                ) : null}
                {showText
                  ? peek.text.map((l, j) => {
                      const i = peek.untouched.length + peek.changed.length + j;
                      return (
                        <LocationRow
                          key={`${l.path}:${l.line}:${l.col}`}
                          loc={l}
                          name={name}
                          active={i === active}
                          onPick={() => pick(i)}
                          onSelect={() => setActive(i)}
                          showText
                        />
                      );
                    })
                  : null}
              </div>
            ) : (
              <p className="px-2.5 py-3 text-ink-3">No uses of {name} found in code.</p>
            )
          ) : null}
          {selected?.outside && unread === selected.outside.id ? (
            <p role="alert" className="px-2.5 py-1.5 text-caption text-red">
              nit couldn't read this file. Try again in a moment.
            </p>
          ) : null}
        </div>

        <footer className="flex h-9 items-center gap-4 bg-inset px-3 text-caption text-ink-3 shadow-hairline-t">
          <span className="flex items-center gap-1.5">
            <Kbd k="ArrowUp" quiet />
            <Kbd k="ArrowDown" quiet /> Move
          </span>
          <span className="flex items-center gap-1.5">
            <Kbd k="Enter" quiet /> {selected?.outside ? "More" : "Open"}
          </span>
          <span className="flex items-center gap-1.5">
            <Kbd k="Mod+[" quiet /> Back
          </span>
        </footer>
      </section>
    </div>
  );
}

function Group({ title, hint, count }: { title: string; hint?: string; count: number }) {
  if (!count) return null;
  return (
    <div className="flex min-w-0 items-baseline gap-2 overflow-hidden px-2.5 pt-2 pb-1 text-caption whitespace-nowrap">
      <span className="shrink-0 font-medium text-ink-2">{title}</span>
      <span className="shrink-0 text-ink-3 tabular-nums">{count}</span>
      {hint ? <span className="min-w-0 truncate text-ink-3">{hint}</span> : null}
    </div>
  );
}

/** Appears only if the lookup takes longer than 150ms, so fast results don't flash. */
function Loading() {
  return (
    <div className="space-y-2 px-2.5 py-2.5 opacity-0 [animation:fade-in_150ms_ease-out_150ms_forwards]">
      {[70, 48, 60].map((w) => (
        <div key={w} style={{ width: `${w}%` }}>
          <Skeleton />
        </div>
      ))}
    </div>
  );
}
