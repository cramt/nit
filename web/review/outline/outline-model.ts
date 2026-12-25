import { firstInRange } from "../../platform/lines";
import type { Side, Symbol as Sym } from "../../platform/types";

export type Entry = Sym & {
  depth: number;
  status: "added" | "changed" | null;
  /** Its name before this diff, when the same symbol was renamed. */
  renamedFrom?: string;
  changedTarget?: { side: Side; line: number };
};

export function jumpTarget(entry: Entry, side: Side, changedView: boolean) {
  return (changedView ? entry.changedTarget : undefined) ?? { side, line: entry.nameLine };
}

type Indexed = { symbol: Sym; depth: number; children: Indexed[] };

function contains(parent: Sym, child: Sym) {
  const startsBefore =
    parent.line < child.line || (parent.line === child.line && (parent.startCol ?? 0) < (child.startCol ?? 0));
  const endsAfter =
    parent.endLine > child.endLine ||
    (parent.endLine === child.endLine && (parent.endCol ?? Infinity) >= (child.endCol ?? Infinity));
  return startsBefore && endsAfter;
}

/** Keep the symbol hierarchy so sibling matching stays within the corresponding parent. */
function indexSymbols(symbols: Sym[]) {
  const stack: Indexed[] = [];
  const roots: Indexed[] = [];
  const all = symbols.map((symbol) => {
    while (stack.length && !contains(stack[stack.length - 1].symbol, symbol)) stack.pop();
    const indexed: Indexed = { symbol, depth: stack.length, children: [] };
    (stack.at(-1)?.children ?? roots).push(indexed);
    stack.push(indexed);
    return indexed;
  });
  return { all, roots };
}

function countBefore(lines: number[], line: number) {
  let lo = 0;
  let hi = lines.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (lines[mid] < line) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/**
 * Where a symbol's untouched lines sit once the diff's own lines are set aside: an untouched line
 * has the same rank on both sides, so two symbols share a line exactly when their ranks overlap.
 * Null when every line of the symbol was touched.
 */
function unchangedRanks(symbol: Sym, touched: Set<number>, touchedSorted: number[]): [number, number] | null {
  let first: number | null = null;
  let last = 0;
  for (let line = symbol.line; line <= symbol.endLine; line++) {
    if (touched.has(line)) continue;
    const rank = line - countBefore(touchedSorted, line);
    first ??= rank;
    last = rank;
  }
  return first === null ? null : [first, last];
}

/**
 * At least half of the old symbol's lines are untouched and inside the new symbol: git's own
 * measure of "the same thing, renamed", applied to one symbol.
 */
function isMostlyKept(old: Sym, oldRanks: [number, number] | null, newRanks: [number, number] | null) {
  if (!oldRanks || !newRanks) return false;
  const shared = Math.min(oldRanks[1], newRanks[1]) - Math.max(oldRanks[0], newRanks[0]) + 1;
  return shared * 2 >= old.endLine - old.line + 1;
}

/** Match both versions of the outline and locate the first edit in each changed symbol. */
export function buildOutline(symbols: Sym[], old: Sym[] | null, added: Set<number>, removed: Set<number>) {
  const current = indexSymbols(symbols);
  const previous = indexSymbols(old ?? []);
  const addedLines = [...added].sort((a, b) => a - b);
  const removedLines = [...removed].sort((a, b) => a - b);
  const matched = new Set<Indexed>();
  const priorFor = new Map<Indexed, Indexed>();
  const renamed = new Set<Indexed>();
  const matchChildren = (next: Indexed[], before: Indexed[]) => {
    const byName = new Map<string, Indexed[]>();
    for (const item of before) {
      const key = JSON.stringify([item.symbol.kind, item.symbol.name]);
      const siblings = byName.get(key) ?? [];
      siblings.push(item);
      byName.set(key, siblings);
    }
    const nextByName = new Map<string, Indexed[]>();
    for (const item of next) {
      const key = JSON.stringify([item.symbol.kind, item.symbol.name]);
      const siblings = nextByName.get(key) ?? [];
      siblings.push(item);
      nextByName.set(key, siblings);
    }
    for (const [key, siblings] of nextByName) {
      const oldSiblings = byName.get(key) ?? [];
      const stable = new Map<number, Indexed[]>();
      for (const item of oldSiblings) {
        if (removed.has(item.symbol.nameLine)) continue;
        const rank = item.symbol.nameLine - countBefore(removedLines, item.symbol.nameLine);
        const atRank = stable.get(rank) ?? [];
        atRank.push(item);
        stable.set(rank, atRank);
      }
      // Unchanged name lines keep their relative position after discounting edits.
      for (const item of siblings) {
        if (added.has(item.symbol.nameLine)) continue;
        const rank = item.symbol.nameLine - countBefore(addedLines, item.symbol.nameLine);
        const prior = stable.get(rank)?.find((candidate) => !matched.has(candidate));
        if (!prior) continue;
        matched.add(prior);
        priorFor.set(item, prior);
      }
      // Changed name lines are paired with remaining siblings in source order.
      let index = 0;
      for (const item of siblings) {
        if (priorFor.has(item)) continue;
        while (index < oldSiblings.length && matched.has(oldSiblings[index])) index++;
        const prior = oldSiblings[index++];
        if (!prior) continue;
        matched.add(prior);
        priorFor.set(item, prior);
      }
    }
    // Renamed: a symbol with no namesake before, and one of the same kind before with none
    // now, are the same symbol when most of the old one's lines are still inside the new one.
    for (const item of next) {
      if (priorFor.has(item)) continue;
      const kept = unchangedRanks(item.symbol, added, addedLines);
      const prior = before.find(
        (candidate) =>
          !matched.has(candidate) &&
          candidate.symbol.kind === item.symbol.kind &&
          isMostlyKept(candidate.symbol, unchangedRanks(candidate.symbol, removed, removedLines), kept),
      );
      if (!prior) continue;
      matched.add(prior);
      priorFor.set(item, prior);
      renamed.add(item);
    }
    for (const item of next) matchChildren(item.children, priorFor.get(item)?.children ?? []);
  };
  matchChildren(current.roots, previous.roots);
  const all: Entry[] = current.all.map((item) => {
    const { symbol, depth } = item;
    const prior = priorFor.get(item)?.symbol;
    const addedLine = firstInRange(addedLines, symbol.line, symbol.endLine);
    const removedLine = prior ? firstInRange(removedLines, prior.line, prior.endLine) : undefined;
    const status = old && !prior ? "added" : addedLine !== undefined || removedLine !== undefined ? "changed" : null;
    const changedTarget =
      addedLine !== undefined
        ? { side: "additions" as const, line: addedLine }
        : removedLine !== undefined
          ? { side: "deletions" as const, line: removedLine }
          : undefined;
    const renamedFrom = renamed.has(item) ? prior?.name : undefined;
    return { ...symbol, depth, status, changedTarget, ...(renamedFrom ? { renamedFrom } : {}) };
  });
  return {
    all,
    removed: previous.all.filter((item) => !matched.has(item)).map((item) => item.symbol),
    changedCount: all.filter((item) => item.status).length,
  };
}
