import type { Event } from "../../base/event";
import { toDisposable } from "../../base/lifecycle";
import { api } from "../../platform/api";
import { conflictFileQuery, conflictsQuery, queryClient } from "../../platform/query";
import { type ConflictPick, getState, setState } from "../../platform/state";
import { Store, useStoreSelector } from "../../platform/store";
import type { ConflictChunk, ConflictFile } from "../../platform/types";

/** The conflict view's state and what its keys do. Nothing here writes until a file is marked resolved. */

type Region = Extract<ConflictChunk, { base: string }>;
export const isRegion = (c: ConflictChunk): c is Region => "base" in c;
export const regionsOf = (file: ConflictFile | undefined) => file?.chunks?.filter(isRegion) ?? [];

const listed = () => queryClient.getQueryData(conflictsQuery.queryKey)?.files ?? [];
const fileAt = (path: string | null) => (path ? queryClient.getQueryData(conflictFileQuery(path).queryKey) : undefined);

/** A file's picks, one per conflict; picks made for another shape of the file don't count. */
export function picksOf(file: ConflictFile | undefined, all = getState().conflict.picks) {
  const n = regionsOf(file).length;
  const kept = file ? all[file.path] : undefined;
  return kept?.length === n ? kept : Array<ConflictPick | null>(n).fill(null);
}

/** The whole file with every pick in place; null while a conflict has none. */
export function resultOf(file: ConflictFile, picks: (ConflictPick | null)[]) {
  let i = 0;
  const parts = (file.chunks ?? []).map((c) => (isRegion(c) ? picks[i++]?.text : c.same));
  return parts.every((p) => p !== undefined) ? parts.join("") : null;
}

/** Opens the view on `path`, or on the first file still in conflict. */
export function openConflicts(path?: string, at = 0) {
  const first = path ?? listed().find((f) => !f.resolved)?.path ?? listed()[0]?.path ?? null;
  setState((s) => ({ view: "conflicts", conflict: { ...s.conflict, path: first, at } }));
}

/** The file `by` places along the list, round from the last to the first and back. */
const beside = (by: 1 | -1) => {
  const files = listed();
  if (!files.length) return undefined;
  const i = files.findIndex((f) => f.path === getState().conflict.path);
  if (i === -1) return files[by === 1 ? 0 : files.length - 1];
  return files[(i + by + files.length) % files.length];
};

/** Whether there is another file to move to. */
export const canMoveFile = () => listed().length > 1;

/** Another file, `by` places along the list; past the last, the first, and before the first, the last. */
export function moveFile(by: 1 | -1) {
  const next = beside(by);
  if (next) openConflicts(next.path);
}

/** Whether there is another conflict to move to: in this file or in another. */
export const canMoveConflict = () => canMoveFile() || regionsOf(fileAt(getState().conflict.path)).length > 1;

/**
 * The next or previous conflict; past the file's last one, the next file, and before its first, the
 * last of the one before. Past the last file it goes round to the first, and back.
 */
export function moveConflict(by: 1 | -1) {
  const { path, at } = getState().conflict;
  const to = at + by;
  const count = regionsOf(fileAt(path)).length;
  if (to >= 0 && to < count) return setState((s) => ({ conflict: { ...s.conflict, at: to } }));
  const next = beside(by);
  if (!next) return;
  // The only file: round to its own other end.
  const regions = next.path === path ? count : (next.regions ?? 1);
  openConflicts(next.path, by === 1 ? 0 : Math.max(0, regions - 1));
}

function pick(next: ConflictPick | null) {
  const { path, at, picks, undo } = getState().conflict;
  const file = fileAt(path);
  if (!path || !regionsOf(file)[at]) return;
  const before = picksOf(file, picks);
  const last = undo.at(-1);
  // Typing is one step to undo, not one per key.
  const typing = next?.how === "edited" && before[at]?.how === "edited" && last?.path === path;
  setState((s) => ({
    conflict: {
      ...s.conflict,
      picks: { ...picks, [path]: before.with(at, next) },
      undo: typing ? undo : [...undo, { path, picks: before }],
    },
  }));
}

/** Whether the conflict in focus has lines to keep both of: a whole file (binary, deleted on a side) has none. */
export const canTakeBoth = () => {
  const { path, at } = getState().conflict;
  return !!regionsOf(fileAt(path))[at];
};

/** Resolves the conflict in focus to a side, or to both in an order. */
export function take(how: Exclude<ConflictPick["how"], "edited" | "rule">) {
  const { path, at } = getState().conflict;
  const region = regionsOf(fileAt(path))[at];
  if (!region) return;
  const text = {
    ours: region.ours,
    theirs: region.theirs,
    "ours-theirs": region.ours + region.theirs,
    "theirs-ours": region.theirs + region.ours,
  };
  pick({ text: text[how], how });
}

/**
 * The wand: every open conflict of the file in focus that a rule resolves gets that result, as
 * one step to undo. Gives the rules it used, one per conflict it resolved.
 */
export function wand() {
  const { path, picks, undo } = getState().conflict;
  const file = fileAt(path);
  if (!path || !file) return [];
  const before = picksOf(file, picks);
  const used: string[] = [];
  const after = regionsOf(file).map((region, i) => {
    if (before[i] || !region.rule) return before[i] ?? null;
    used.push(region.rule.name);
    return { text: region.rule.text, how: "rule" as const, rule: region.rule.name };
  });
  if (used.length)
    setState((s) => ({
      conflict: { ...s.conflict, picks: { ...picks, [path]: after }, undo: [...undo, { path, picks: before }] },
    }));
  return used;
}

/** Opens the conflict in focus again: what was picked for it is dropped. */
export const clear = () => pick(null);

export const edit = (text: string) => pick({ text, how: "edited" });

/** Whether there is a pick to undo. */
export const canUndo = () => getState().conflict.undo.length > 0;

/**
 * What the merge view's keys can do now, by the list and the file in focus, which the query cache
 * holds and not the store: one string, so its change can be followed (`onDidChangeConflictData`).
 */
export const conflictKeysNow = () => `${canMoveFile()}${canMoveConflict()}${canTakeBoth()}`;

/** The conflict list or a conflict file was read, written or dropped. */
export const onDidChangeConflictData: Event<void> = (listener) =>
  toDisposable(
    queryClient.getQueryCache().subscribe(({ query }) => {
      const [key] = query.queryKey;
      if (key === conflictsQuery.queryKey[0] || key === conflictFileQuery("").queryKey[0]) listener();
    }),
  );

export function undo() {
  const { undo, picks } = getState().conflict;
  const last = undo.at(-1);
  if (!last) return;
  // To the conflict it was made on, so what changes is what you see.
  const now = picks[last.path] ?? [];
  const changed = last.picks.findIndex((p, i) => p !== (now[i] ?? null));
  setState((s) => ({
    conflict: {
      ...s.conflict,
      path: last.path,
      at: Math.max(0, changed),
      picks: { ...s.conflict.picks, [last.path]: last.picks },
      undo: s.conflict.undo.slice(0, -1),
    },
  }));
}

/** After a write: the list and the file are read again, and the view moves to what is left. */
async function wrote(path: string) {
  await queryClient.invalidateQueries({ queryKey: conflictsQuery.queryKey });
  // Dropped, not asked again: a resolved path has nothing to read until it is put back.
  queryClient.removeQueries({ queryKey: conflictFileQuery(path).queryKey });
  setState((s) => {
    const { [path]: _, ...picks } = s.conflict.picks;
    return { conflict: { ...s.conflict, picks, undo: s.conflict.undo.filter((u) => u.path !== path) } };
  });
}

/** The paths being written: a second press meanwhile would write over what the first is reading. */
const underWay = new Store<{ paths: readonly string[] }>({ paths: [] });

/** Whether `path` is being written now. */
export const isWriting = (path: string | null) => !!path && underWay.get().paths.includes(path);

/** The same, for a component: a press while it writes shows the write under way. */
export const useWriting = (path: string | null) => useStoreSelector(underWay, (s) => !!path && s.paths.includes(path));

/**
 * Waits for a write to `path`, one at a time; a failed one keeps the picks and undo, and reads the
 * file again. Says whether you are still on it after: you may have gone on, or left.
 */
async function writing(path: string, write: () => Promise<unknown>) {
  if (isWriting(path)) return false;
  underWay.set((s) => ({ paths: [...s.paths, path] }));
  try {
    await write();
  } catch (e) {
    await queryClient.invalidateQueries({ queryKey: conflictsQuery.queryKey });
    await queryClient.invalidateQueries({ queryKey: conflictFileQuery(path).queryKey });
    throw e;
  } finally {
    underWay.set((s) => ({ paths: s.paths.filter((p) => p !== path) }));
  }
  await wrote(path);
  return getState().view === "conflicts" && getState().conflict.path === path;
}

/** To the next file in conflict, when there is one left. */
function goOn() {
  const left = listed().find((f) => !f.resolved);
  if (left) openConflicts(left.path);
}

/**
 * Writes the file in focus with its picks and stages it. Throws with the server's reason, or with
 * what to do first where there is nothing to write yet.
 */
export async function markResolved() {
  const path = getState().conflict.path;
  const file = fileAt(path);
  // A resolved file's text is dropped once written: there is none to read.
  if (!file)
    throw new Error(
      listed().find((f) => f.path === path)?.resolved
        ? "This file is resolved already."
        : "nit is still reading this file.",
    );
  if (!file.chunks) {
    const has = sidesOf(file);
    throw new Error(
      has.ours && has.theirs
        ? "This file has no lines to merge: keep one side's file."
        : "This file has no lines to merge: keep a side's file, or delete it.",
    );
  }
  const picks = picksOf(file);
  const text = resultOf(file, picks);
  if (text == null) {
    const open = picks.filter((p) => !p).length;
    setState((s) => ({ conflict: { ...s.conflict, at: picks.findIndex((p) => !p) } }));
    throw new Error(open === 1 ? "Pick a side for this conflict first." : `Pick a side for ${open} conflicts first.`);
  }
  if (await writing(file.path, () => api.resolveConflict({ path: file.path, seen: file.seen, text }))) goOn();
}

/** Which sides have the file; a path both sides have is kept, never deleted, as a whole file. */
export const sidesOf = (file: ConflictFile) => ({
  ours: ["both-modified", "both-added", "deleted-by-them", "added-by-us"].includes(file.kind),
  theirs: ["both-modified", "both-added", "deleted-by-us", "added-by-them"].includes(file.kind),
});

/** The file in focus has no text to merge and a side without it: deleting it is a choice. */
export function canDeleteFile() {
  const file = fileAt(getState().conflict.path);
  if (!file || file.chunks) return false;
  const has = sidesOf(file);
  return !(has.ours && has.theirs);
}

/** For a path with no text to merge: one side's file, or no file. */
export async function takeFile(side: "ours" | "theirs" | "delete") {
  const file = fileAt(getState().conflict.path);
  if (!file || file.chunks || (side === "delete" && !canDeleteFile())) return;
  if (await writing(file.path, () => api.resolveConflict({ path: file.path, seen: file.seen, take: side }))) goOn();
}

/** A side for what is in focus: the conflict, or the whole file where it has no lines to merge. */
export async function takeSide(side: "ours" | "theirs") {
  const file = fileAt(getState().conflict.path);
  if (file && !file.chunks) return takeFile(side);
  take(side);
}

/** Stages a generated file as it is now, after the tool that writes it made it again. */
export async function stage(path: string) {
  await api.stageConflict(path);
  await queryClient.invalidateQueries({ queryKey: conflictsQuery.queryKey });
}

/** Says the file in focus is one a tool writes: set aside from now on, for everyone once committed. */
export async function markGenerated(path: string) {
  const { file } = await api.markGenerated(path);
  await queryClient.invalidateQueries({ queryKey: conflictsQuery.queryKey });
  await queryClient.invalidateQueries({ queryKey: conflictFileQuery(path).queryKey });
  return file;
}

/** Puts a path nit resolved back in conflict, as it was. */
export async function startOver(path: string) {
  await writing(path, () => api.startOverConflict(path));
  if (getState().view === "conflicts") openConflicts(path);
}

/**
 * Ends the merge and puts the checkout back as it was before it. The list is read again at once, so
 * the view closes without waiting for the next refresh. Throws with the server's reason.
 */
export async function abortMerge() {
  await api.abortMerge();
  await queryClient.invalidateQueries({ queryKey: conflictsQuery.queryKey });
}
