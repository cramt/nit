import { byLengthAsc, Fzf } from "fzf";

/**
 * fzf's own algorithm (camelCase and word-boundary bonuses), best first, with the matched
 * character positions for highlighting.
 */
export function fuzzyMatch<T>(list: readonly T[], query: string, text: (t: T) => string, limit = Infinity) {
  if (!query) return list.map((item) => ({ item, positions: [] as number[] }));
  // fzf's option types are conditional on the item type and can't resolve for a generic T.
  const fzf = new Fzf(list as readonly unknown[], {
    selector: text as (v: unknown) => string,
    tiebreakers: [byLengthAsc],
    limit,
  });
  return fzf.find(query).map((r) => ({ item: r.item as T, positions: [...r.positions] }));
}

/**
 * Paints matched characters with the CSS Custom Highlight API: no wrapper elements, no
 * re-render. Each `[data-hl=key]` element's text gets the positions `marks` holds for it.
 */
export function paintMatches(name: string, root: ParentNode | null, marks: Map<string, number[]>) {
  if (typeof CSS === "undefined" || !("highlights" in CSS)) return;
  const ranges: Range[] = [];
  for (const el of root?.querySelectorAll<HTMLElement>("[data-hl]") ?? []) {
    const text = el.firstChild;
    const pos = marks.get(el.dataset.hl ?? "");
    if (!pos?.length || text?.nodeType !== Node.TEXT_NODE) continue;
    const len = (text as Text).length;
    const sorted = pos.filter((p) => p < len).sort((a, b) => a - b);
    for (let i = 0; i < sorted.length; ) {
      let j = i;
      while (j + 1 < sorted.length && sorted[j + 1] === sorted[j] + 1) j++;
      const r = new Range();
      r.setStart(text, sorted[i]);
      r.setEnd(text, sorted[j] + 1);
      ranges.push(r);
      i = j + 1;
    }
  }
  if (ranges.length) CSS.highlights.set(name, new Highlight(...ranges));
  else CSS.highlights.delete(name);
}
