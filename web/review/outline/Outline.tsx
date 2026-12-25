import type { FileDiffMetadata } from "@pierre/diffs";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { type ListRange, Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import { FileCoReview, useFileCoReview } from "../../ai/FileCoReview";
import { scheduleAtNextFrame } from "../../base/async";
import { IClipboardService } from "../../platform/clipboardService";
import { DEFAULT_WIDTHS, ILayoutService, isOutlinePanelShown } from "../../platform/layoutService";
import { changedLines } from "../../platform/lines";
import { ILookupService } from "../../platform/lookupService";
import { enclosingSymbolsOf, INavigationService } from "../../platform/navigationService";
import { type Outline, useImpact, useOutline } from "../../platform/query";
import { currentFileOf } from "../../platform/reviewService";
import { useStore } from "../../platform/state";
import type { ImpactSymbol, Side } from "../../platform/types";
import { useHeld } from "../../platform/useHeld";
import { useService } from "../../platform/useService";
import { EmptyLine } from "../../ui/EmptyState";
import { Field } from "../../ui/Field";
import { fuzzyMatch, paintMatches } from "../../ui/fuzzyMatch";
import { IconButton } from "../../ui/IconButton";
import { ArrowRight, Copy, List, Search, SidebarCollapse, SidebarExpand } from "../../ui/icons";
import { type MenuItem, RightClick } from "../../ui/Menu";
import { Resizer } from "../../ui/Resizer";
import { TextSegmented } from "../../ui/Segmented";
import { Tabs } from "../../ui/Tabs";
import { IntelStatus } from "./IntelStatus";
import { buildOutline, type Entry, jumpTarget } from "./outline-model";

/**
 * One letter per kind, on a chip of its colour as editors draw symbol icons: legible on the panel
 * in every theme (the colours are the theme service's --symbol-* picks), the name still the focus.
 */
const KIND: Record<string, { letter: string; color: string }> = {
  function: { letter: "ƒ", color: "var(--symbol-function)" },
  method: { letter: "m", color: "var(--symbol-function)" },
  class: { letter: "C", color: "var(--symbol-class)" },
  interface: { letter: "I", color: "var(--symbol-type)" },
  type: { letter: "T", color: "var(--symbol-type)" },
  module: { letter: "M", color: "var(--ink-2)" },
  constant: { letter: "c", color: "var(--symbol-variable)" },
  macro: { letter: "#", color: "var(--ink-2)" },
  enum: { letter: "E", color: "var(--symbol-class)" },
  variable: { letter: "v", color: "var(--symbol-variable)" },
  field: { letter: "f", color: "var(--ink-2)" },
  table: { letter: "T", color: "var(--symbol-class)" },
  view: { letter: "V", color: "var(--symbol-class)" },
  policy: { letter: "P", color: "var(--symbol-type)" },
  trigger: { letter: "!", color: "var(--symbol-function)" },
  index: { letter: "i", color: "var(--ink-2)" },
  rule: { letter: ".", color: "var(--symbol-class)" },
  keyframes: { letter: "K", color: "var(--symbol-function)" },
  suite: { letter: "D", color: "var(--symbol-type)" },
  test: { letter: "t", color: "var(--symbol-variable)" },
};
const kindOf = (k: string) => KIND[k] ?? { letter: k.slice(0, 1), color: "var(--ink-2)" };

/**
 * Hides or shows the outline (O). It sits in the outline's header while open and at the right
 * of the code header while closed, mirroring the file list's toggle on the left.
 */
export function OutlineToggle() {
  const layout = useService(ILayoutService);
  const open = useStore(isOutlinePanelShown);
  return (
    <IconButton label={open ? "Hide outline" : "Show outline"} keys="O" onClick={() => layout.showPanel("outline")}>
      {open ? <SidebarCollapse className="-scale-x-100" /> : <SidebarExpand className="-scale-x-100" />}
    </IconButton>
  );
}

/** Right-click on a symbol: go to it, find its references, copy its name. */
function symbolMenu(target: Element, lookups: ILookupService, clipboard: IClipboardService): MenuItem[] | null {
  const row = target.closest<HTMLElement>("[data-symbol]");
  const name = row?.dataset.symbol;
  if (!row || !name) return null;
  const go = () => row.click();
  return [
    { label: "Go to", icon: <ArrowRight />, run: go },
    {
      label: (
        <>
          Find references to <code className="font-mono text-caption text-ink">{name}</code>
        </>
      ),
      icon: <List />,
      keys: "g r",
      run: () => {
        go();
        void lookups.lookUp("references", { name });
      },
    },
    null,
    { label: "Copy name", icon: <Copy />, run: () => clipboard.copy(name, "the name") },
  ];
}

type Item = { entry: Entry; side: Side; removed?: boolean } | { heading: string };
const ListPad = () => <div className="h-1.5" />;

/** How long the last file's outline stays while the next one's is read, before the wait is said. */
const HELD_MS = 200;

/** The outline to show: the file's symbols with what the change did to each, or, for a file opened
 * outside the review, its symbols alone. */
function outlineOf(file: FileDiffMetadata | undefined, outline: Outline | undefined) {
  if (!outline) return null;
  if (!file) return buildOutline(outline.new ?? [], null, new Set(), new Set());
  const { added, removed: gone } = changedLines(file);
  return buildOutline(outline.new ?? [], file.type === "new" ? [] : outline.old, added, gone);
}

export function OutlinePanel() {
  const navigation = useService(INavigationService);
  const lookups = useService(ILookupService);
  const clipboard = useService(IClipboardService);
  const layout = useService(ILayoutService);
  const browse = useStore((s) => s.browse);
  // A file opened outside the review has symbols but no changes.
  const openFile = useStore((s) => (s.browse ? undefined : currentFileOf(s)));
  const openPath = browse?.path ?? openFile?.name;
  // A file opened outside the review has no diff to match, so no old side.
  const read = useOutline(openPath, openFile?.prevName, !browse);
  const loaded = read ? { path: openPath, file: openFile, outline: read } : null;
  // Changing files, the last one's outline stays a moment: the panel doesn't blink.
  const held = useHeld(loaded, HELD_MS);
  const isHeld = held !== loaded;
  const { path, file, outline } = held ?? { path: openPath, file: openFile, outline: undefined };
  // What outside this change still uses each declaration the change touches.
  const impact = useImpact(file?.name);
  const reviewCursor = useStore((s) => s.cursor);
  const browseLine = browse?.line;
  const cursor = browseLine ? { side: "additions" as const, line: browseLine } : reviewCursor;
  // A review reads its changes first; a file with none (or one opened outside the review) lists all.
  const [changedFirst, setChangedFirst] = useState(true);
  // Once the change has a co-review, what it said of the file you are on has a tab beside the outline.
  const reviewed = useStore((s) => !!s.data?.coreview) && !browse;
  const coReview = useFileCoReview(openFile?.name);
  const [wanted, setTab] = useState<"outline" | "coreview">("outline");
  const tab = reviewed ? wanted : "outline";
  const [filter, setFilter] = useState("");
  // The filter's field takes a row of a narrow panel, so it is there only while you filter.
  const [filtering, setFiltering] = useState(false);
  const closeFilter = () => {
    setFilter("");
    setFiltering(false);
  };
  const width = useStore((s) => s.widths.outline);

  const view = outlineOf(file, outline);

  const here =
    !isHeld && cursor?.side === "additions" ? enclosingSymbolsOf(outline?.new, cursor.line).at(-1) : undefined;
  const onlyChanged = changedFirst && !!view?.changedCount;
  const shown = view ? (onlyChanged ? view.all.filter((e) => e.status) : view.all) : [];
  // Filtering flattens the tree and ranks by fzf; matched letters are painted, not wrapped.
  const q = filter.trim();
  const found = q ? fuzzyMatch(shown, q, (e) => e.name) : null;
  const rows = found ? found.map((r) => ({ ...r.item, depth: 0 })) : shown;
  // One virtualized list: a file can have thousands of symbols, and only the visible rows are drawn.
  const removed = view?.removed ?? [];
  const items: Item[] = [
    ...rows.map((entry) => ({ entry, side: "additions" as const })),
    ...(removed.length ? [{ heading: "Removed" }] : []),
    ...removed.map((s) => ({ entry: { ...s, depth: 0, status: null }, side: "deletions" as const, removed: true })),
  ];
  const scroller = useRef<HTMLElement | null>(null);
  const list = useRef<VirtuosoHandle>(null);
  const visible = useRef<ListRange>({ startIndex: 0, endIndex: 0 });
  // Matched letters are painted with CSS highlights; rows mount as they scroll in, so repaint then too.
  const marks = new Map(found?.map((r) => [`${r.item.line}:${r.item.name}`, r.positions]));
  const paint = () => paintMatches("nit-outline", scroller.current, marks);
  useEffect(() => paintMatches("nit-outline", scroller.current, marks), [marks]);
  useEffect(() => () => void CSS.highlights?.delete("nit-outline"), []);
  // Follow the cursor: the symbol it's in stays in view as you move through the code.
  const hereIndex = here ? rows.findIndex((e) => e === here || (e.line === here.line && e.name === here.name)) : -1;
  // Another file's symbols: from the one the cursor is in, or the top, before they are painted.
  // biome-ignore lint/correctness/useExhaustiveDependencies: where the list opens, once for each file
  useLayoutEffect(() => {
    list.current?.scrollToIndex(hereIndex >= 0 ? { index: hereIndex, align: "center" } : 0);
  }, [path]);
  useEffect(() => {
    if (hereIndex < 0) return;
    // A frame later: when the outline has just arrived, the list takes its new rows first.
    const scrolling = scheduleAtNextFrame(() => {
      const { startIndex, endIndex } = visible.current;
      if (hereIndex < startIndex || hereIndex > endIndex)
        list.current?.scrollToIndex({ index: hereIndex, align: "center" });
    });
    return () => scrolling.dispose();
  }, [hereIndex]);

  return (
    <aside
      className="relative flex min-h-0 max-w-[30vw] shrink-0 flex-col bg-canvas shadow-hairline-l max-[1099px]:max-w-[calc(100vw-48px)]"
      style={{ width }}
      aria-label="Outline"
    >
      <Resizer
        edge="left"
        label="Resize the outline"
        value={width}
        min={200}
        max={layout.getMaxPanelWidth("outline")}
        onChange={(px) => layout.setPanelWidth("outline", px)}
        onReset={() => layout.setPanelWidth("outline", DEFAULT_WIDTHS.outline)}
      />
      <header className={`flex h-12 shrink-0 items-center gap-2 pl-3 ${reviewed ? "pr-2 shadow-hairline-b" : "pr-3"}`}>
        {reviewed ? (
          <Tabs
            label="What the panel shows"
            value={tab}
            onChange={setTab}
            options={[
              { value: "outline", label: "Outline" },
              { value: "coreview", label: "Co-review", count: coReview?.waiting.length || undefined },
            ]}
          />
        ) : (
          <>
            <span className="text-body font-medium text-ink">Outline</span>
            {view ? <span className="text-caption text-ink-3 tabular-nums">{view.all.length}</span> : null}
          </>
        )}
        <span className="ml-auto flex items-center gap-0.5">
          {tab === "outline" ? (
            <IconButton
              label={filtering ? "Close the filter" : "Filter symbols"}
              aria-expanded={filtering}
              // The press keeps the field's focus, or leaving it empty would close it before this does.
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => (filtering ? closeFilter() : setFiltering(true))}
            >
              <Search />
            </IconButton>
          ) : null}
          <OutlineToggle />
        </span>
      </header>
      {tab === "coreview" ? (
        coReview ? (
          <FileCoReview said={coReview} />
        ) : (
          <EmptyLine className="flex-1 px-3">The co-review said nothing about this file.</EmptyLine>
        )
      ) : (
        <>
          {/* Every symbol changed (a new file): "Changed" would list the same, so there is no choice to show. */}
          {view && view.changedCount === view.all.length ? null : (
            <div className={`flex h-7 shrink-0 items-center gap-1 px-2 ${reviewed ? "mt-1.5" : ""}`}>
              <TextSegmented
                label="Which symbols"
                value={onlyChanged ? "changed" : "all"}
                onChange={(v) => setChangedFirst(v === "changed")}
                options={[
                  {
                    value: "changed",
                    label: (
                      <>
                        Changed{view ? <span className="ml-1 text-ink-3 tabular-nums">{view.changedCount}</span> : null}
                      </>
                    ),
                  },
                  {
                    value: "all",
                    label: (
                      <>All{view ? <span className="ml-1 text-ink-3 tabular-nums">{view.all.length}</span> : null}</>
                    ),
                  },
                ]}
              />
            </div>
          )}

          {filtering ? (
            <div className="shrink-0 px-2 pt-1.5 pb-1">
              <Field
                autoFocus
                icon={<Search />}
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                // Left empty, it goes: a filter you typed stays on screen with what it hides.
                onBlur={() => (filter.trim() ? undefined : closeFilter())}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && rows[0]) {
                    const target = jumpTarget(rows[0], "additions", onlyChanged);
                    void navigation.revealSymbol(rows[0], target.side, target.line);
                  } else if (e.key === "Escape" && filter) setFilter("");
                  else if (e.key === "Escape") closeFilter();
                  else return;
                  e.preventDefault();
                  e.stopPropagation();
                }}
                placeholder="Filter symbols"
                aria-label="Filter symbols"
                spellCheck={false}
              />
            </div>
          ) : null}
          <RightClick
            resolve={(target) => symbolMenu(target, lookups, clipboard)}
            className={`flex min-h-0 flex-1 flex-col ${isHeld ? "pointer-events-none" : ""}`}
          >
            <div className="shrink-0 px-1.5 empty:hidden">
              {!outline ? <EmptyLine>Reading symbols…</EmptyLine> : null}
              {outline && !outline.new && !outline.old ? (
                <EmptyLine>No outline for this file type yet.</EmptyLine>
              ) : null}
              {view && filter.trim() && !rows.length ? (
                <EmptyLine>No symbol matches “{filter.trim()}”.</EmptyLine>
              ) : null}
              {view && onlyChanged && !filter.trim() && !rows.length ? (
                <EmptyLine>No symbols changed in this file.</EmptyLine>
              ) : null}
            </div>
            <Virtuoso
              // One list for every file, kept when it has no rows: mounted anew, it draws nothing on its first frame.
              initialTopMostItemIndex={hereIndex >= 0 ? { index: hereIndex, align: "center" } : 0}
              ref={list}
              className="min-h-0 flex-1"
              scrollerRef={(el) => {
                scroller.current = el instanceof HTMLElement ? el : null;
              }}
              data={items}
              computeItemKey={(_, item) =>
                "heading" in item ? `h:${item.heading}` : `${item.side}:${item.entry.line}:${item.entry.name}`
              }
              increaseViewportBy={280}
              rangeChanged={(r) => {
                visible.current = r;
              }}
              itemsRendered={paint}
              components={{ Header: ListPad, Footer: ListPad }}
              itemContent={(_, item) =>
                "heading" in item ? (
                  <div className="px-3.5 pt-3 pb-1 text-caption font-medium text-ink-3">{item.heading}</div>
                ) : (
                  <div className="px-1.5">
                    <SymbolRow
                      entry={item.entry}
                      active={
                        !item.removed &&
                        (here === item.entry || (here?.line === item.entry.line && here.name === item.entry.name))
                      }
                      removed={item.removed}
                      side={item.side}
                      changedView={!item.removed && onlyChanged}
                      impact={impact?.get(item.entry.name)}
                    />
                  </div>
                )
              }
            />
          </RightClick>
        </>
      )}
      <IntelStatus path={openPath} />
    </aside>
  );
}

function SymbolRow({
  entry,
  active = false,
  removed = false,
  side,
  changedView = false,
  impact,
}: {
  entry: Entry;
  active?: boolean;
  removed?: boolean;
  side: Side;
  changedView?: boolean;
  impact?: ImpactSymbol;
}) {
  const navigation = useService(INavigationService);
  const k = kindOf(entry.kind);
  // Only for the row the count is about: a removed declaration's uses are what it breaks.
  const used = impact && impact.removed === removed ? impact : undefined;
  const usedBy = used
    ? `${removed ? "still used" : "used"} on ${used.uses} ${used.uses === 1 ? "line" : "lines"} in ${used.files} ${
        used.files === 1 ? "file" : "files"
      } this change doesn't touch${used.ambiguous ? " (by name)" : used.byString ? " (where SQL or a string names it)" : ""}`
    : "";
  return (
    <button
      type="button"
      onClick={() => {
        const target = jumpTarget(entry, side, changedView);
        void navigation.revealSymbol(entry, target.side, target.line);
      }}
      data-symbol={entry.name}
      title={`${entry.kind} ${entry.name}, lines ${entry.line}–${entry.endLine}${usedBy ? `, ${usedBy}` : ""}`}
      className={`flex h-7 w-full min-w-0 items-center gap-1.5 rounded-control pr-2 text-left transition-colors hover:bg-hover ${
        active ? "bg-selected" : ""
      }`}
      style={{ paddingLeft: 8 + Math.min(entry.depth, 6) * 12 }}
    >
      {/* A removed symbol keeps its kind's letter, on a red chip: red text alone can't be read on
          some themes' panels. Its struck-through name says the rest. */}
      <span
        aria-hidden
        className="flex size-4 shrink-0 items-center justify-center rounded-chip font-mono text-micro font-medium"
        style={{
          color: k.color,
          background: `color-mix(in oklch, ${removed ? "var(--red)" : k.color} ${removed ? 26 : 16}%, transparent)`,
        }}
      >
        {k.letter}
      </span>
      <span
        className={`min-w-0 flex-1 truncate text-body ${removed ? "text-ink-3 line-through decoration-red/60" : active ? "text-ink" : "text-ink-2"}`}
      >
        <span data-hl={`${entry.line}:${entry.name}`}>{entry.name}</span>
        {entry.renamedFrom ? (
          <span className="ml-1.5 text-caption text-ink-3" title={`Renamed from ${entry.renamedFrom}`}>
            <span aria-hidden>← </span>
            <span className="sr-only">renamed from </span>
            {entry.renamedFrom}
          </span>
        ) : null}
      </span>
      {used ? (
        <span
          className={`shrink-0 font-mono text-micro leading-none tabular-nums ${removed ? "text-orange" : "text-ink-3"}`}
        >
          <span aria-hidden>↗</span>
          {used.uses}
          <span className="sr-only"> uses outside this change</span>
        </span>
      ) : null}
      {entry.status ? (
        <span
          className={`size-1.5 shrink-0 rounded-full ${entry.status === "added" ? "bg-green" : "bg-orange"}`}
          title={entry.status === "added" ? "Added in this diff" : "Changed in this diff"}
        />
      ) : null}
    </button>
  );
}
