import type { CodeViewFileItem, DiffTokenEventBaseProps, TokenEventBase } from "@pierre/diffs";
import { CodeView, type CodeViewHandle, useStableCallback } from "@pierre/diffs/react";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { createCounter } from "../base/createCounter";
import { hashText } from "../base/hash";
import { IHoverService } from "../platform/hoverService";
import { isFilesPanelShown, isOutlinePanelShown } from "../platform/layoutService";
import { ILookupService } from "../platform/lookupService";
import { enclosingSymbolsOf, INavigationService } from "../platform/navigationService";
import { fileQuery, useOutline } from "../platform/query";
import { getState, setState, useStore } from "../platform/state";
import { useTheme } from "../platform/themeService";
import { ITokenLinkService, isLinkModifier } from "../platform/tokenLinkService";
import { useService, useServices } from "../platform/useService";
import { Chip } from "../ui/Chip";
import { IconButton } from "../ui/IconButton";
import { ArrowLeft, Xmark } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { RightClick } from "../ui/Menu";
import { HIGHLIGHTER } from "./Code";
import { CODE_SCROLL, DIFF_CSS, revealIn, useCodeMetrics, usePagedCode } from "./code-view";
import { FilePath } from "./FilePath";
import { FilesToggle } from "./files/FileList";
import { fileMenu } from "./line-menu";
import { OutlineToggle } from "./outline/Outline";
import { openPackage } from "./PackageCard";
import { PeekAnnotation } from "./Peek";
import { StaleBar } from "./StaleBar";
import { StickyScope } from "./StickyScope";

type Peek = { peek: true };
// CodeView only updates a controlled item when its version changes.
/**
 * Each item a new version, page-wide: Pierre compares an item's version with the last it drew, which
 * can be from before this pane last mounted, so a counter per mount would repeat one.
 */
const nextFileVersion = createCounter();

/**
 * A file outside the review, opened from a definition or reference: read-only, with the same
 * navigation as the diff (⌘-click, gd, gr, the outline). ⌘[ or Esc goes back.
 */
export function FilePane() {
  const services = useServices();
  const lookups = useService(ILookupService);
  const navigation = useService(INavigationService);
  const hover = useService(IHoverService);
  const tokenLinks = useService(ITokenLinkService);
  const browse = useStore((s) => s.browse);
  const peekAt = useStore((s) => s.peek?.at);
  const sidebar = useStore(isFilesPanelShown);
  const outlineOpen = useStore(isOutlinePanelShown);
  const outline = useOutline(browse?.path, undefined, false);
  const { darkThemeName, lightThemeName, resolvedColorScheme } = useTheme();
  const path = browse?.path;
  const line = browse?.line;
  const rev = useStore((s) => s.rev);
  // Outside the review, so not in the diff the version comes from: read it again each time it
  // opens (what was cached shows meanwhile), or an edit made since would never show.
  const text = useQuery({ ...fileQuery(rev, path ?? ""), enabled: !!path, staleTime: 0 });
  const contents = text.data?.new ?? null;

  // The file's length, for the line count shown with it.
  useEffect(() => {
    if (!path || contents === null) return;
    // Counted, not split: a 30,000-line file would be copied into as many strings.
    let lines = 1;
    for (let i = contents.indexOf("\n"); i !== -1; i = contents.indexOf("\n", i + 1)) lines++;
    setState((s) => (s.browse?.path === path ? { browse: { ...s.browse, lines } } : {}));
  }, [path, contents]);

  const ready = contents !== null;
  // CodeView draws only the rows near the viewport: a 30,000-line file opens as fast as a small one.
  const view = useRef<CodeViewHandle<Peek, undefined>>(null);
  const metrics = useCodeMetrics();
  const peekLine = peekAt?.line;
  const items = useMemo<CodeViewFileItem<Peek>[]>(
    () =>
      path && contents !== null
        ? [
            {
              id: path,
              type: "file",
              version: nextFileVersion(),
              // The highlight cache is keyed by this: a changed file must not reuse the old colouring.
              file: { name: path, contents, cacheKey: `${path}:${hashText(contents)}` },
              annotations: peekLine ? [{ lineNumber: peekLine, metadata: { peek: true } }] : [],
            },
          ]
        : [],
    [path, contents, peekLine],
  );
  useEffect(() => {
    if (ready && line && path) revealIn(view.current, path, line);
  }, [ready, line, path]);
  usePagedCode(view, path);
  // A range dragged over the line numbers; it holds until the cursor line moves off its start.
  const [dragged, setDragged] = useState<{ start: number; end: number } | null>(null);
  const selected =
    path && line ? { id: path, range: dragged?.start === line ? dragged : { start: line, end: line } } : null;
  const renderPeek = useStableCallback(() => <PeekAnnotation />);
  const [scroller, setScroller] = useState<HTMLElement | null>(null);
  const containerRef = useStableCallback((node: HTMLElement | null) => {
    node?.setAttribute("data-diff-scroll", "");
    setScroller(node);
  });

  const wrap = useStore((s) => s.prefs.wrap);
  const options = {
    theme: { dark: darkThemeName, light: lightThemeName },
    themeType: resolvedColorScheme,
    overflow: wrap ? ("wrap" as const) : ("scroll" as const),
    disableFileHeader: true,
    enableLineSelection: true,
    controlledSelection: true,
    onLineSelected: (range: { start: number; end: number } | null) => {
      const b = getState().browse;
      if (!range || !b) return;
      const start = Math.min(range.start, range.end);
      setDragged({ start, end: Math.max(range.start, range.end) });
      setState({ browse: { ...b, line: start } });
    },
    itemMetrics: metrics,
    preferredHighlighter: HIGHLIGHTER,
    lineHoverHighlight: "number" as const,
    unsafeCSS: DIFF_CSS,
    onTokenEnter: (t: TokenEventBase | DiffTokenEventBaseProps, e: PointerEvent) => {
      const b = getState().browse;
      if (b)
        tokenLinks.enterToken(
          t.tokenElement,
          e,
          { path: b.path, side: "additions", line: t.lineNumber },
          t.lineCharStart,
        );
    },
    onTokenLeave: (t: TokenEventBase | DiffTokenEventBaseProps) => tokenLinks.leaveToken(t.tokenElement),
    onTokenClick: async (t: TokenEventBase | DiffTokenEventBaseProps, e: MouseEvent) => {
      const b = getState().browse;
      if (!b) return;
      setState({ browse: { ...b, line: t.lineNumber } });
      if (!isLinkModifier(e)) return;
      e.preventDefault();
      const at = { path: b.path, side: "additions" as const, line: t.lineNumber };
      if (openPackage(hover, t.tokenElement, at.path, t.lineCharStart)) return;
      if (!(await tokenLinks.isIdentifierAt(at, t.lineCharStart))) return;
      void lookups.lookUp("definition", { col: t.lineCharStart });
    },
  };

  if (!browse) return null;
  // pnpm's store paths are unreadable; a dependency shows from its package name on.
  const dep = browse.path.lastIndexOf("node_modules/");
  const shown = dep === -1 ? browse.path : browse.path.slice(dep + "node_modules/".length);
  const scope = enclosingSymbolsOf(outline?.new, browse.line).slice(-2);

  return (
    <main className="@container/pane flex min-w-0 flex-1 flex-col bg-page">
      <header className="flex h-12 shrink-0 items-center gap-2 px-3 shadow-hairline-b @2xl/pane:gap-3 @2xl/pane:px-4">
        {sidebar ? null : <FilesToggle />}
        <IconButton label="Back" keys="Mod+[" onClick={() => navigation.goBack()}>
          <ArrowLeft />
        </IconButton>
        <FilePath path={shown} fullPath={browse.path} scope={scope} />
        <Chip className="@max-lg/pane:hidden">{dep === -1 ? "Not in this review" : "Dependency"}</Chip>
        <StaleBar />
        <div className="ml-auto flex shrink-0 items-center gap-1.5">
          <span className="flex @max-xl/pane:hidden">
            <Kbd k="Esc" quiet />
          </span>
          <IconButton label="Back to the review" keys="Esc" onClick={() => navigation.goBack()}>
            <Xmark />
          </IconButton>
        </div>
        {outlineOpen ? null : <OutlineToggle />}
      </header>
      <div className="relative min-h-0 flex-1">
        {items.length ? (
          <RightClick
            resolve={(target) => fileMenu(target, services, selected?.range ?? null)}
            className="relative h-full"
          >
            <StickyScope
              scroller={scroller}
              path={browse.path}
              symbols={outline?.new}
              source={contents}
              onJump={(sym) => void navigation.revealSymbol(sym, "additions")}
            />
            <CodeView<Peek, undefined>
              key={browse.path}
              ref={view}
              className={CODE_SCROLL}
              containerRef={containerRef}
              items={items}
              options={options}
              selectedLines={selected}
              renderAnnotation={renderPeek}
            />
          </RightClick>
        ) : (
          <p className="px-4 py-3 text-body text-ink-3">
            {text.error ? text.error.message : text.isPending ? "Reading…" : "This file isn't in the working tree."}
          </p>
        )}
      </div>
    </main>
  );
}
