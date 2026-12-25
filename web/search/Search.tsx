import { useDebouncedValue } from "@tanstack/react-pacer/debouncer";
import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { GroupedVirtuoso, type GroupedVirtuosoHandle } from "react-virtuoso";
import { scheduleAtNextFrame } from "../base/async";
import { MutableDisposable } from "../base/lifecycle";
import { api } from "../platform/api";
import { isFilesPanelShown } from "../platform/layoutService";
import { INavigationService } from "../platform/navigationService";
import { FIXED } from "../platform/query";
import { type State, setState, useStore } from "../platform/state";
import type { SearchMatch } from "../platform/types";
import { useService } from "../platform/useService";
import { CodeBlock, langFor } from "../review/Code";
import { StaleBar } from "../review/StaleBar";
import { UpdateBadge } from "../settings/UpdateBadge";
import { IconButton } from "../ui/IconButton";
import { DocMagnifyingGlass, Xmark } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { basename, dirname } from "../ui/paths";
import { Spinner } from "../ui/Spinner";
import { Tooltip } from "../ui/Tooltip";
import { rangeIn } from "./marks";

type Results = { matches: SearchMatch[]; next: string | null; regexError?: string; error?: string };

/** A run of lines from one file: one or more matches with the lines around them. */
type Excerpt = { path: string; start: number; lines: string[]; hits: Map<number, [number, number][]> };

// Coming back to the screen (Back from a result) shows the same results (kept by Query) at the
// same match: the match is kept here, with the search it belongs to.
const memo = { key: "", active: 0 };

const keyOf = (s: State["search"]) => `${s.regex ? 1 : 0}${s.caseSensitive ? 1 : 0}${s.query}`;

/** Groups matches by file and merges matches whose surrounding lines touch into one excerpt. */
function excerpts(matches: SearchMatch[]) {
  const byFile = new Map<string, SearchMatch[]>();
  for (const m of matches) {
    const list = byFile.get(m.path);
    if (list) list.push(m);
    else byFile.set(m.path, [m]);
  }
  const groups: { path: string; count: number; excerpts: number }[] = [];
  const all: Excerpt[] = [];
  const flat: SearchMatch[] = [];
  const excerptOf: number[] = []; // flat match → its excerpt
  for (const [path, ms] of byFile) {
    ms.sort((a, b) => a.line - b.line);
    const first = all.length;
    for (const m of ms) {
      const start = m.line - m.before.length;
      const lines = [...m.before, m.text, ...m.after];
      let ex = all.length > first ? all[all.length - 1] : undefined;
      if (ex && start <= ex.start + ex.lines.length) {
        const end = ex.start + ex.lines.length;
        ex.lines.push(...lines.slice(end - start));
      } else {
        ex = { path, start, lines, hits: new Map() };
        all.push(ex);
      }
      ex.hits.set(m.line, m.ranges);
      flat.push(m);
      excerptOf.push(all.length - 1);
    }
    groups.push({ path, count: ms.length, excerpts: all.length - first });
  }
  return { groups, all, flat, excerptOf };
}

/**
 * Marks every match in the rendered excerpts with the CSS Custom Highlight API, over the syntax
 * colours: no wrapper elements, so the highlighted HTML stays as Pierre made it.
 */
function paint(root: HTMLElement | null, all: Excerpt[], active: SearchMatch | undefined) {
  if (!root || typeof CSS === "undefined" || !("highlights" in CSS)) return;
  const hits: Range[] = [];
  const current: Range[] = [];
  for (const el of root.querySelectorAll<HTMLElement>("[data-excerpt]")) {
    const ex = all[Number(el.dataset.excerpt)];
    if (!ex) continue;
    const lines = el.querySelectorAll(".line");
    for (const [n, ranges] of ex.hits) {
      const line = lines[n - ex.start];
      if (!line) continue;
      const into = active?.path === ex.path && active.line === n ? current : hits;
      for (const [a, b] of ranges) {
        const r = rangeIn(line, a, b);
        if (r) into.push(r);
      }
    }
  }
  CSS.highlights.set("nit-search", new Highlight(...hits));
  CSS.highlights.set("nit-search-current", new Highlight(...current));
  return current[0];
}

/** Long lines scroll sideways: bring the current match into view inside its excerpt. */
function reveal(range: Range | undefined) {
  const pre = range?.startContainer.parentElement?.closest("pre");
  if (!range || !pre) return;
  const r = range.getBoundingClientRect();
  const box = pre.getBoundingClientRect();
  if (r.right > box.right - 24) pre.scrollLeft += r.right - box.right + box.width / 3;
  else if (r.left < box.left + 48) pre.scrollLeft = 0;
}

function Toggle({
  on,
  label,
  keys,
  onClick,
  children,
}: {
  on: boolean;
  label: string;
  keys: string;
  onClick: () => void;
  children: string;
}) {
  return (
    <Tooltip label={label} keys={keys}>
      <button
        type="button"
        aria-pressed={on}
        aria-label={label}
        onClick={onClick}
        className={`h-6 min-w-6 rounded-control px-1.5 font-mono text-caption transition-colors ${
          on
            ? "bg-accent-tint text-accent-ink inset-ring inset-ring-accent"
            : "text-ink-3 hover:bg-hover hover:text-ink"
        }`}
      >
        {children}
      </button>
    </Tooltip>
  );
}

/**
 * Search across the whole repo as its own screen, like an editor's project search: every file
 * with matches, each match in a highlighted excerpt with the lines around it. ↑↓ move between
 * matches, Enter opens one (Back returns here), Esc leaves.
 */
export function SearchPane() {
  const navigation = useService(INavigationService);
  const search = useStore((s) => s.search);
  // What is searched: this branch's folder as it is on disk, not the base and not the host.
  const branch = useStore((s) => s.data?.branch ?? "");
  const base = useStore((s) => s.data?.base ?? "");
  const files = useStore((s) => s.files);
  const rev = useStore((s) => s.rev);
  const sidebar = useStore(isFilesPanelShown);
  // Live as you type, after a short pause; the toggles wait with it.
  const [term] = useDebouncedValue(search, { wait: 120 });
  const key = keyOf(term);
  const [active, setActive] = useState(memo.key === key ? memo.active : 0);
  const list = useRef<GroupedVirtuosoHandle>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const inReview = new Set(files.map((f) => f.name));
  const set = (patch: Partial<State["search"]>) => setState((s) => ({ search: { ...s.search, ...patch } }));

  // Page by page as the list nears its end. A newer search wins over a slower older one, and the
  // older results stay on screen until it answers.
  const typed = !!search.query.trim();
  const q = useInfiniteQuery({
    queryKey: ["search", rev, term.query, term.regex, term.caseSensitive],
    queryFn: ({ pageParam }) => api.search(term.query, term.regex, term.caseSensitive, pageParam),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
    enabled: !!term.query.trim(),
    placeholderData: keepPreviousData,
    retry: false,
    ...FIXED,
  });
  // The folder is searched as it is on disk: what the change removed is only on the base, so it
  // is asked for apart and shown above the results. A plain-text search only.
  const removed = useQuery({
    queryKey: ["search-removed", rev, term.query],
    queryFn: () => api.searchRemoved(term.query).catch(() => []),
    enabled: !term.regex && term.query.trim().length >= 3,
    placeholderData: keepPreviousData,
    ...FIXED,
  });
  const gone = (typed && !term.regex ? (removed.data ?? []) : []).flatMap((m) => {
    const index = files.findIndex((f) => f.name === m.path || f.prevName === m.path);
    return index === -1 ? [] : [{ ...m, index }];
  });
  const pages = typed ? q.data?.pages : undefined;
  const results = useMemo((): Results | null => {
    // Say so: an empty screen would read as "nothing typed yet".
    if (typed && q.error) return { matches: [], next: null, error: q.error.message };
    if (!pages) return null;
    return {
      matches: pages.flatMap((p) => p.matches),
      next: pages.at(-1)?.next ?? null,
      regexError: pages[0]?.regexError,
    };
  }, [typed, q.error, pages]);
  const loading = typed && (term !== search || q.isFetching);

  // A new search's first answer starts at its first match.
  const answered = typed && !q.isPlaceholderData && !!q.data;
  useEffect(() => {
    if (!answered || memo.key === key) return;
    memo.key = key;
    setActive(0);
    list.current?.scrollToIndex({ index: 0 });
  }, [answered, key]);
  useEffect(() => {
    memo.active = active;
  }, [active]);

  const more = () => {
    if (q.hasNextPage && !q.isFetchingNextPage) void q.fetchNextPage();
  };

  const { groups, all, flat, excerptOf } = excerpts(results?.matches ?? []);
  const current = flat[active];

  // Repaint when rows mount (scrolling, highlighting finishing) and when the current match moves.
  const latest = useRef({ all, current });
  useLayoutEffect(() => {
    latest.current = { all, current };
    reveal(paint(scroller.current, all, current));
  }, [all, current]);
  useEffect(() => {
    const root = scroller.current;
    if (!root) return;
    // One repaint a frame, however many rows changed.
    const repaint = new MutableDisposable();
    const observer = new MutationObserver(() => {
      repaint.value = scheduleAtNextFrame(() => paint(root, latest.current.all, latest.current.current));
    });
    observer.observe(root, { childList: true, subtree: true });
    return () => {
      observer.disconnect();
      repaint.dispose();
      CSS.highlights?.delete("nit-search");
      CSS.highlights?.delete("nit-search-current");
    };
  }, []);

  // Back from a result: the list comes back where you left it, the current match centred.
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, on mount
  useEffect(() => {
    const i = excerptOf[active];
    if (i) scheduleAtNextFrame(() => list.current?.scrollToIndex({ index: i, align: "center" }));
  }, []);

  const openAt = (path: string, line: number) => {
    navigation.openLocation({ path, line });
    setState({ marking: true });
  };
  // Enter before the answer is in opens its first match once it is, not one of the search before.
  const isAnswered = !loading || (answered && term === search);
  const opensFirst = useRef<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: once the answer to that Enter is in
  useEffect(() => {
    const asked = opensFirst.current;
    if (asked === null || !isAnswered) return;
    opensFirst.current = null;
    if (asked === keyOf(search) && flat[0]) openAt(flat[0].path, flat[0].line);
  }, [isAnswered]);
  const at = useRef(active);
  useLayoutEffect(() => {
    at.current = active;
  }, [active]);
  const move = (d: number) => {
    if (!flat.length) return;
    const next = Math.min(flat.length - 1, Math.max(0, at.current + d));
    at.current = next; // key repeat can outrun renders
    setActive(next);
    list.current?.scrollIntoView({ index: excerptOf[next], behavior: "auto" });
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const mod = e.metaKey || e.ctrlKey;
    if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) move(1);
    else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) move(-1);
    else if (e.key === "PageDown") move(10);
    else if (e.key === "PageUp") move(-10);
    else if (e.key === "Enter" && (e.target as Element).closest("button, a")) return;
    else if (e.key === "Enter" && !isAnswered) opensFirst.current = keyOf(search);
    else if (e.key === "Enter" && current) openAt(current.path, current.line);
    else if (e.key === "Escape") navigation.closeSearch();
    else if (mod && e.altKey && e.code === "KeyR") set({ regex: !search.regex });
    else if (mod && e.altKey && e.code === "KeyC") set({ caseSensitive: !search.caseSensitive });
    else if (mod && e.key === "f") input.current?.select();
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  /** Click picks the match on that line (or the excerpt's first); double-click opens the line. */
  const lineAt = (e: React.MouseEvent, ex: Excerpt) => {
    const line = (e.target as Element).closest(".line");
    const lines = line?.parentElement ? [...line.parentElement.children].filter((c) => c.matches(".line")) : [];
    return line ? ex.start + lines.indexOf(line) : null;
  };
  const pick = (exIndex: number, line: number | null) => {
    const onLine = flat.findIndex((m, i) => excerptOf[i] === exIndex && m.line === line);
    setActive(onLine !== -1 ? onLine : excerptOf.indexOf(exIndex));
  };

  const fileCount = groups.length;
  const summary =
    !results || results.error
      ? null
      : results.matches.length
        ? `${results.matches.length}${results.next ? "+" : ""} ${results.matches.length === 1 ? "result" : "results"} in ${fileCount}${results.next ? "+" : ""} ${fileCount === 1 ? "file" : "files"}`
        : "No results";

  return (
    <section
      aria-label="Search the repository"
      tabIndex={-1}
      onKeyDown={onKeyDown}
      className="flex min-w-0 flex-1 flex-col bg-page outline-none"
    >
      <header className="flex h-12 shrink-0 items-center gap-2.5 bg-surface px-4 shadow-hairline-b">
        {sidebar ? null : <UpdateBadge />}
        <DocMagnifyingGlass width={16} height={16} className="shrink-0 text-ink-3" />
        <input
          ref={input}
          // biome-ignore lint/a11y/noAutofocus: the screen exists to type into
          autoFocus
          value={search.query}
          onChange={(e) => set({ query: e.target.value })}
          onFocus={(e) => e.currentTarget.select()}
          placeholder={`Search ${branch || "the repository"} as it is on disk…`}
          aria-label="Search text"
          spellCheck={false}
          className="min-w-0 flex-1 bg-transparent font-mono text-reading text-ink outline-none placeholder:font-sans placeholder:text-ink-3"
        />
        {loading ? <Spinner /> : null}
        <StaleBar />
        <span className="shrink-0 text-caption text-ink-3 tabular-nums">
          {summary && current && flat.length ? `${active + 1} of ${summary}` : summary}
        </span>
        <span className="flex shrink-0 items-center gap-1">
          <Toggle
            on={search.caseSensitive}
            label="Match case"
            keys="Mod+Alt+c"
            onClick={() => set({ caseSensitive: !search.caseSensitive })}
          >
            Aa
          </Toggle>
          <Toggle
            on={search.regex}
            label="Regular expression"
            keys="Mod+Alt+r"
            onClick={() => set({ regex: !search.regex })}
          >
            .*
          </Toggle>
        </span>
        <IconButton label="Close search" keys="Esc" onClick={() => navigation.closeSearch()}>
          <Xmark />
        </IconButton>
      </header>

      {results?.regexError ? (
        <p className="shrink-0 bg-orange-tint px-4 py-1.5 text-caption text-ink-2">
          Not a valid regex, so this is a plain-text search: {results.regexError}
        </p>
      ) : null}

      {gone.length ? (
        <details open className="shrink-0 bg-surface shadow-hairline-b">
          <summary className="flex h-8 cursor-default items-center gap-1.5 px-4 text-caption text-ink-2 select-none">
            <span className="font-medium text-ink">
              {gone.length} {gone.length === 1 ? "line" : "lines"} this change removed
            </span>
            <span className="text-ink-3">{base ? `was on ${base}, no longer on disk` : "no longer on disk"}</span>
          </summary>
          <ul className="max-h-[30vh] overflow-y-auto pb-1.5">
            {gone.map((m) => (
              <li key={`${m.path}:${m.line}`}>
                <button
                  type="button"
                  onClick={() => void navigation.goToLine(m.index, "deletions", m.line)}
                  className="flex h-7 w-full items-center gap-2.5 px-4 text-left hover:bg-hover"
                >
                  <span className="min-w-0 flex-1 truncate font-mono text-caption text-ink-2">{m.text.trim()}</span>
                  <span className="shrink-0 font-mono text-micro text-ink-3">
                    {m.path}:{m.line}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </details>
      ) : null}

      <div ref={scroller} className="flex min-h-0 flex-1 flex-col">
        {groups.length ? (
          <GroupedVirtuoso
            ref={list}
            className="min-h-0 flex-1"
            groupCounts={groups.map((g) => g.excerpts)}
            endReached={more}
            increaseViewportBy={400}
            groupContent={(gi) => {
              const g = groups[gi];
              return (
                <div className="flex h-9 items-center gap-1.5 bg-surface px-4 shadow-hairline-y">
                  <button
                    type="button"
                    onClick={() => openAt(g.path, all.find((x) => x.path === g.path)?.start ?? 1)}
                    className="flex min-w-0 items-baseline gap-1.5 overflow-hidden text-left hover:[&>span:first-child]:underline"
                  >
                    <span className="min-w-0 truncate text-body font-medium text-ink">{basename(g.path)}</span>
                    <span className="min-w-0 shrink-999 truncate text-caption text-ink-3">
                      {dirname(g.path).replace(/\/$/, "")}
                    </span>
                  </button>
                  {inReview.has(g.path) ? (
                    <span className="flex h-5 shrink-0 items-center rounded-chip bg-orange-tint px-1.5 text-micro font-medium text-orange-ink">
                      in review
                    </span>
                  ) : null}
                  <span className="ml-auto shrink-0 text-caption text-ink-3 tabular-nums">
                    {g.count} {g.count === 1 ? "match" : "matches"}
                  </span>
                </div>
              );
            }}
            itemContent={(i) => {
              const ex = all[i];
              const continued = i > 0 && all[i - 1].path === ex.path;
              const here = current && excerptOf[active] === i ? current.line : undefined;
              return (
                // biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: the screen owns the keyboard (arrows + Enter)
                <div
                  data-excerpt={i}
                  onClick={(e) => pick(i, lineAt(e, ex))}
                  onDoubleClick={(e) => openAt(ex.path, lineAt(e, ex) ?? ex.start)}
                  className="cursor-default px-2 text-body [&_pre]:!bg-transparent [&_pre]:overflow-x-auto [&_pre]:py-1 [&_pre]:[scrollbar-width:none]"
                >
                  {continued ? (
                    <div aria-hidden className="mx-2 flex h-4 items-center">
                      <span className="h-px flex-1 bg-[repeating-linear-gradient(90deg,var(--line)_0_4px,transparent_4px_8px)]" />
                    </div>
                  ) : null}
                  <CodeBlock source={ex.lines.join("\n")} lang={langFor(ex.path)} startLine={ex.start} mark={here} />
                </div>
              );
            }}
          />
        ) : (
          <div className="flex flex-1 flex-col items-center justify-center gap-1 px-8 text-center">
            <span className="text-ink-2">
              {results?.error ? "Search failed" : results ? "No results" : "Search every file in the repository"}
            </span>
            <span className="text-caption text-ink-3">
              {results?.error
                ? results.error === "not found"
                  ? "This nit server is older than the page. Restart nit."
                  : results.error
                : results
                  ? "Try fewer words, or turn off match case."
                  : "Start with *.ts or src/ to narrow it."}
            </span>
          </div>
        )}
      </div>

      <footer className="flex h-9 shrink-0 items-center gap-3 bg-surface px-4 text-caption text-ink-3 shadow-hairline-t">
        <span className="flex items-center gap-1">
          <Kbd k="ArrowUp" quiet /> <Kbd k="ArrowDown" quiet /> Next match
        </span>
        <span className="flex items-center gap-1">
          <Kbd k="Enter" quiet /> Open
        </span>
        <span className="flex items-center gap-1">
          <Kbd k="Mod+[" quiet /> Back to results
        </span>
        <span className="ml-auto flex items-center gap-1">
          <Kbd k="Esc" quiet /> Close
        </span>
      </footer>
    </section>
  );
}
