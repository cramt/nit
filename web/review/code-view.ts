import type { CodeViewHandle } from "@pierre/diffs/react";
import { type RefObject, useEffect } from "react";
import { scheduleAtNextFrame } from "../base/async";
import { IReviewService } from "../platform/reviewService";
import { getState, type Point, setState, useStore } from "../platform/state";
import type { Side } from "../platform/types";
import { useService } from "../platform/useService";

/** How near the pane's top or bottom the cursor row can be before nit scrolls to show it. */
const EDGE = 48;

/** The code rows CodeView has drawn: Pierre draws them inside a shadow root. */
function drawnRows(selector = "[data-line]") {
  const root = document.querySelector("diffs-container")?.shadowRoot;
  return [...(root?.querySelectorAll<HTMLElement>(selector) ?? [])];
}

/**
 * Pierre's own rule (getAnnotationSide): a change row's type names its side; any other row
 * takes its column's, where only the split view's old column has data-deletions.
 */
function sideOf(row: HTMLElement): Side {
  const type = row.dataset.lineType;
  if (type === "change-deletion") return "deletions";
  if (type === "change-addition") return "additions";
  return row.closest("[data-deletions]") ? "deletions" : "additions";
}

/** The drawn row for one side + line number. */
export function findRow(side: Side, line: number) {
  return drawnRows(`[data-line="${line}"]`).find((r) => sideOf(r) === side);
}

/** How many frames the line menu waits for the cursor's row to be drawn after scrolling to it. */
const MENU_TRIES = 10;

/**
 * The menu of the cursor's line, from the keyboard (Shift+F10): opened under the line's start, as
 * a right-click there would open it. The line is brought into view first: one scrolled away may
 * not be drawn (CodeView draws only the rows near the screen), and the menu needs its row.
 */
export function openLineMenu() {
  const s = getState();
  const at = s.browse ? { side: "additions" as const, line: s.browse.line } : s.cursor;
  if (!at) return;
  revealCode?.(at);
  let tries = MENU_TRIES;
  const open = () => {
    const row = findRow(at.side, at.line);
    if (row) openMenuAt(row);
    else if (tries-- > 0) scheduleAtNextFrame(open);
  };
  open();
}

function openMenuAt(row: HTMLElement) {
  const box = row.getBoundingClientRect();
  row.dispatchEvent(
    new MouseEvent("contextmenu", {
      bubbles: true,
      composed: true,
      cancelable: true,
      button: 2,
      clientX: box.left,
      clientY: box.bottom,
    }),
  );
}

/** A code row's height at a code size (Settings): the same rounding as --diffs-line-height in styles/code.css. */
const lineHeightOf = (size: number) => Math.ceil(size * 1.6);

export function useCodeMetrics() {
  const size = useStore((s) => s.prefs.fontSize);
  return { lineHeight: lineHeightOf(size) };
}

export const CODE_SCROLL = "h-full overflow-auto overscroll-contain [contain:strict] [overflow-anchor:none]";

// biome-ignore lint/suspicious/noExplicitAny: either pane's CodeView, whatever its annotations
type AnyCodeView = CodeViewHandle<any, undefined>;

/**
 * Brings a line into view in a CodeView: a drawn row gets the usual centre-or-nudge; CodeView
 * only draws rows near the viewport, so a far line is centred by CodeView itself.
 */
export function revealIn(view: AnyCodeView | null, id: string, line: number, side?: Side) {
  if (findRow(side ?? "additions", line)) revealLine(side ?? "additions", line, 0);
  else
    view?.scrollTo({
      type: "line",
      id,
      lineNumber: line,
      ...(side ? { side } : {}),
      align: "center",
      behavior: "instant",
    });
}

export function revealLine(side: "additions" | "deletions", line: number, tries = 10) {
  const el = findRow(side, line);
  const scroller = document.querySelector<HTMLElement>("[data-diff-scroll]");
  if (!el || !scroller) {
    if (tries > 0) scheduleAtNextFrame(() => revealLine(side, line, tries - 1));
    return;
  }
  const row = el.getBoundingClientRect();
  const box = scroller.getBoundingClientRect();
  if (row.bottom < box.top || row.top > box.bottom)
    scroller.scrollTop += row.top - box.top - (box.height - row.height) / 2;
  else if (row.top < box.top + EDGE) scroller.scrollTop -= box.top + EDGE - row.top;
  else if (row.bottom > box.bottom - EDGE) scroller.scrollTop += row.bottom - (box.bottom - EDGE);
}

/** Pages the code on screen by `pages` of its height (Space, Ctrl+F, Ctrl+D), while a pane shows code. */
export let pageCode: ((pages: number) => void) | null = null;
/** Scrolls a line of the code on screen into view, drawn or not, while a pane shows code. */
export let revealCode: ((at: Point) => void) | null = null;

/** Makes this pane's code, CodeView item `id`, the one the page keys scroll while it is mounted. */
export function usePagedCode(view: RefObject<AnyCodeView | null>, id: string | undefined) {
  const review = useService(IReviewService);
  useEffect(() => {
    if (!id) return;
    const mine = (pages: number) => scrollCode(review, view.current, id, pages);
    // A file outside the review has one side: CodeView takes no side for it.
    const reveal = (at: Point) => revealIn(view.current, id, at.line, getState().browse ? undefined : at.side);
    pageCode = mine;
    revealCode = reveal;
    return () => {
      if (pageCode === mine) pageCode = null;
      if (revealCode === reveal) revealCode = null;
    };
  }, [review, view, id]);
}

/** Below this pane width a split diff has no room for two columns of code: it shows unified. */
export const SPLIT_MIN = 700;
/** Whether the diff on screen has room for a split view: Toggle split is off while it hasn't. */
export const doesSplitFit = () => getState().splitFits;
/** The diff pane says whether its width fits two columns, as it resizes. */
export function setSplitFits(fits: boolean) {
  if (fits !== getState().splitFits) setState({ splitFits: fits });
}

/** The cursor line and how far below the code's top it is, when it is on screen. */
function cursorOnScreen(box: DOMRect) {
  const s = getState();
  const point = s.browse ? { side: "additions" as const, line: s.browse.line } : s.cursor;
  const row = point && findRow(point.side, point.line)?.getBoundingClientRect();
  return point && row && row.top >= box.top && row.bottom <= box.bottom ? { point, at: row.top - box.top } : null;
}

/** The first line below the scope lines at the top of the code, and how far down it is. */
function topLine(box: DOMRect) {
  let top: { point: Point; at: number } | null = null;
  for (const r of drawnRows()) {
    const at = r.getBoundingClientRect().top - box.top;
    if (at >= EDGE && (!top || at < top.at)) top = { point: { side: sideOf(r), line: Number(r.dataset.line) }, at };
  }
  return top;
}

/**
 * Scrolls the code by `pages` of its height (negative goes up), the cursor line with it, as Vim's
 * Ctrl+F and Ctrl+D do: the line a page on from the cursor takes the cursor's place on screen, so
 * ↓ or c goes on from the code you see. A cursor you scrolled away from starts at the top line.
 */
function scrollCode(review: IReviewService, view: AnyCodeView | null, id: string, pages: number) {
  const scroller = document.querySelector<HTMLElement>("[data-diff-scroll]");
  if (!scroller) return;
  const box = scroller.getBoundingClientRect();
  const from = view ? (cursorOnScreen(box) ?? topLine(box)) : null;
  const rows = Math.round((Math.abs(pages) * box.height) / lineHeightOf(getState().prefs.fontSize));
  const next = from && review.cursorFrom(from.point, Math.sign(pages) * Math.max(1, rows));
  if (!view || !from || !next) {
    // A picture has no lines: only the scroll.
    scroller.scrollTop += Math.sign(pages) * Math.round(Math.abs(pages) * box.height);
    return;
  }
  view.scrollTo({
    type: "line",
    id,
    lineNumber: next.line,
    ...(getState().browse ? {} : { side: next.side }),
    align: "start",
    // Off the edges, where the cursor's own reveal would scroll again.
    offset: Math.min(Math.max(from.at, EDGE), box.height - 2 * EDGE),
    behavior: "instant",
  });
  // Drawn now, not next frame, so the next key finds the rows where they are.
  view.getInstance()?.render(true);
  review.putCursor(next);
}

// Inside Pierre's shadow root: the cursor row, quiet separators, the comment gutter button, and
// search marks (ui/marks.ts).
export const DIFF_CSS = `
* { font-style: normal !important; } /* themes italicise comments and keywords; nit doesn't */
[data-line][data-selected-line] { box-shadow: inset 2px 0 0 var(--accent), inset 0 0 0 999px var(--accent-tint); }
[data-separator-content] { font-family: var(--diffs-header-font-family); font-size: 12px; letter-spacing: 0; color: var(--ink-3); }
[data-expand-button] { color: var(--ink-3); transition: color 100ms, background-color 100ms; }
@media (hover: hover) { [data-expand-button]:hover { color: var(--ink); background-color: var(--hover); } }
[data-gutter-utility-slot] button { background: var(--accent-solid); color: var(--on-accent); border-radius: 4px; box-shadow: 0 1px 2px oklch(0 0 0 / 0.25); }
[data-nit-hover] { background-color: var(--selected); border-radius: 2px; }
[data-nit-link] { text-decoration: underline; text-underline-offset: 3px; cursor: pointer; }
::highlight(nit-find) { background-color: color-mix(in oklch, var(--orange) 30%, transparent); }
`;
