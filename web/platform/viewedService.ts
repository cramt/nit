import type { FileDiffMetadata } from "@pierre/diffs";
import { createServiceId } from "./instantiation";
import type { INotificationService } from "./notificationService";
import { hiddenChangeKindsOf } from "./preferencesService";
import type { IReviewService } from "./reviewService";
import type { State } from "./state";
import type { IStore } from "./store";

/** The store's fields this service owns (viewed marks), and what it reads to order and set files aside. */
export type ViewedSlice = Pick<
  State,
  | "viewed"
  | "changedSinceViewed"
  | "sinceViewed"
  | "files"
  | "current"
  | "categories"
  | "prefs"
  | "data"
  | "rev"
  | "settingsOpen"
  | "settingsSection"
>;

/** Whether the file list sets this file aside (Hide generated / tests / docs / viewed). */
export function isFileSetAside(name: string, s: Pick<State, "categories" | "prefs" | "viewed">) {
  return isKindSetAside(name, s) || (s.prefs.hideViewed && s.viewed.has(name));
}

/** Set aside for what it is (generated, tests, docs, formatting only), not for being viewed. */
function isKindSetAside(name: string, s: Pick<State, "categories" | "prefs">) {
  const category = s.categories[name];
  return (
    (category === "generated" && s.prefs.hideGenerated) ||
    (category === "test" && s.prefs.hideTests) ||
    (category === "docs" && s.prefs.hideDocs) ||
    (category === "formatting" && hiddenChangeKindsOf(s.prefs).length > 0)
  );
}

/**
 * Whether j (`1`) or k (`-1`) stops at a file. j goes on to what the list shows. k goes back to
 * a viewed file too, hidden or not: hiding viewed files keeps the list short, and doesn't stop you
 * looking at one again. Neither stops at what is set aside for its kind.
 */
function stopsAt(name: string, direction: 1 | -1, s: Pick<State, "categories" | "prefs" | "viewed">) {
  return direction === 1 ? !isFileSetAside(name, s) : !isKindSetAside(name, s);
}

/**
 * What the file list shows of the files, and what it sets aside. The viewed counts are of every
 * file in the change, shown or set aside, so the progress, the Hide menu and the "changed" chip
 * count the same files.
 */
export type Listed = {
  /** The names it shows, in the files' order. */
  shown: string[];
  /** How many it sets aside. */
  hidden: number;
  /** The files marked viewed. */
  viewed: number;
  /** The files that changed since you viewed them: how many, and the first's index. */
  changed: number;
  firstChanged: number;
};

type ListedFrom = Pick<State, "files" | "categories" | "prefs" | "viewed" | "changedSinceViewed">;
/** The last answer for a list of files, held as long as the list is. */
const listedFor = new WeakMap<ListedFrom["files"], { from: ListedFrom; out: Listed }>();

/**
 * [`Listed`], worked out again only when what decides it changes: the store's selectors run on
 * every change of state (each cursor move), and a big review has 100,000 files. The same answer
 * is the same object, so a selector that returns a part of it changes nothing.
 */
export function listedOf(s: ListedFrom): Listed {
  const listed = listedFor.get(s.files);
  const from = listed?.from;
  if (
    listed &&
    from?.categories === s.categories &&
    from.prefs === s.prefs &&
    from.viewed === s.viewed &&
    from.changedSinceViewed === s.changedSinceViewed
  )
    return listed.out;
  const out: Listed = { shown: [], hidden: 0, viewed: 0, changed: 0, firstChanged: -1 };
  s.files.forEach((f, i) => {
    if (s.viewed.has(f.name)) out.viewed++;
    if (s.changedSinceViewed.has(f.name)) {
      out.changed++;
      if (out.firstChanged === -1) out.firstChanged = i;
    }
    if (isFileSetAside(f.name, s)) out.hidden++;
    else out.shown.push(f.name);
  });
  // The last answer's parts that didn't change keep their identity.
  if (listed && sameNames(listed.out.shown, out.shown)) out.shown = listed.out.shown;
  listedFor.set(s.files, {
    from: {
      files: s.files,
      categories: s.categories,
      prefs: s.prefs,
      viewed: s.viewed,
      changedSinceViewed: s.changedSinceViewed,
    },
    out,
  });
  return out;
}

const sameNames = (a: string[], b: string[]) => a.length === b.length && a.every((n, i) => n === b[i]);

/**
 * Whether j (`1`) or k (`-1`) has another file to open: they go round the list in its order (the
 * reading order when it is on), so only a file alone where they stop has nowhere to go.
 */
export function hasAdjacentFile(
  s: Pick<State, "files" | "current" | "categories" | "prefs" | "viewed" | "data">,
  direction: 1 | -1,
) {
  return fileOrderOf(s).some((i) => i !== s.current && stopsAt(s.files[i].name, direction, s));
}

type Guide = NonNullable<State["data"]>["guide"] | null | undefined;
/** The last order for a list of files, with the guide it followed. */
const orderFor = new WeakMap<State["files"], { guide: Guide; out: readonly number[] }>();

/**
 * The file list as `files` indices, in the order it shows them: Claude's guide when it's on.
 * Selectors and key checks ask on every change of state, so the same files and guide give the
 * same list, not a new one.
 */
export function fileOrderOf(s: Pick<State, "files" | "prefs" | "data">): readonly number[] {
  const guide = s.prefs.guided ? s.data?.guide : null;
  const kept = orderFor.get(s.files);
  if (kept && kept.guide === guide) return kept.out;
  const indexByName = new Map(s.files.map((f, i) => [f.name, i]));
  const out = guide
    ? guide.flatMap((chapter) => chapter.files.flatMap((name) => indexByName.get(name) ?? []))
    : s.files.map((_, i) => i);
  orderFor.set(s.files, { guide, out });
  return out;
}

/** The files j, k and v open from the one at `index`: the next, the previous and the next unviewed. */
export function neighboursOf(
  index: number,
  s: Pick<State, "files" | "prefs" | "data" | "categories" | "viewed">,
): number[] {
  const order = fileOrderOf(s);
  const at = order.indexOf(index);
  if (at === -1) return [];
  const isShown = (i: number) => !isFileSetAside(s.files[i].name, s);
  const [before, after] = [order.slice(0, at), order.slice(at + 1)];
  // Each goes round the list's ends.
  const ahead = [...after, ...before];
  const unviewed = ahead.find((i) => isShown(i) && !s.viewed.has(s.files[i].name));
  const back = [...before, ...after].findLast((i) => stopsAt(s.files[i].name, -1, s));
  const found = [ahead.find(isShown), back, unviewed].filter((i) => i !== undefined);
  return [...new Set(found)];
}

/** Which files you've viewed, and moving through the ones the list shows. */
export interface IViewedService {
  /** Marks several files viewed or not at once (a folder from the tree's menu). */
  markViewed(paths: string[], isViewed: boolean): void;
  /** Marks the open file viewed or not; marked, the next unviewed file opens (unless `advance` is false). */
  toggleCurrentFileViewed(advance?: boolean): void;
  /** Marks every file the list shows viewed. */
  markShownViewed(): void;
  /** Takes every viewed mark off, with Undo. */
  clearViewed(): void;
  /**
   * j / k: the next file the list shows, or the one before this, viewed or not (`stopsAt`); past
   * the list's end it goes round to its start, and back.
   */
  openAdjacentFile(direction: 1 | -1): void;
  /** The next file the list shows that isn't viewed, after the open one, wrapping around. */
  openNextUnviewed(): void;
  /**
   * The next file that changed since you viewed it, after the open one, wrapping around. When the
   * open one is the only one, it shows what changed there since you viewed it.
   */
  openNextChanged(): void;
  /** Marks made in another page of the review or on GitHub, or put back after a save that failed. */
  applyMarks(paths: string[], isViewed: boolean): void;
  /** GitHub refused your marks: they stay in nit, and why is said. */
  sayRefused(reason: string): void;
}

export const IViewedService = createServiceId<IViewedService>("viewedService");

const SAVE_FAILED = "Couldn't save viewed state. Is nit still running?";
const plural = (n: number) => `${n} ${n === 1 ? "file" : "files"}`;

export class ViewedService implements IViewedService {
  constructor(
    private readonly _state: IStore<ViewedSlice>,
    private readonly _saveViewed: (paths: string[], isViewed: boolean, rev: string) => Promise<unknown>,
    private readonly _notifications: INotificationService,
    private readonly _review: Pick<IReviewService, "openFile">,
  ) {}

  applyMarks(paths: string[], isViewed: boolean) {
    const s = this._state.get();
    const viewed = new Set(s.viewed);
    const changedSinceViewed = new Set(s.changedSinceViewed);
    for (const path of paths) {
      if (isViewed) viewed.add(path);
      else viewed.delete(path);
      if (isViewed) changedSinceViewed.delete(path);
    }
    this._state.set({ viewed, changedSinceViewed, sinceViewed: null });
  }

  sayRefused(reason: string) {
    this._notifications.notify(`GitHub didn't take your viewed files: ${reason}`, {
      label: "Settings",
      run: () => this._state.set({ settingsOpen: true, settingsSection: "github" }),
    });
  }

  markViewed(paths: string[], isViewed: boolean) {
    if (!paths.length) return;
    this.applyMarks(paths, isViewed);
    this._saveViewed(paths, isViewed, this._state.get().rev).catch((e: unknown) => {
      // nit is away (fetch's own failure), or it refused: a file changed since the page read it.
      // Nothing was saved, so the marks go back to what they were.
      this._notifications.error(e instanceof TypeError || !(e instanceof Error) ? SAVE_FAILED : e.message);
      this.applyMarks(paths, !isViewed);
    });
  }

  toggleCurrentFileViewed(advance = true) {
    const s = this._state.get();
    const file: FileDiffMetadata | undefined = s.files[s.current];
    if (!file) return;
    const isViewed = !s.viewed.has(file.name);
    this.markViewed([file.name], isViewed);
    if (isViewed && advance) this.openNextUnviewed();
  }

  markShownViewed() {
    const s = this._state.get();
    const paths = listedOf(s).shown.filter((n) => !s.viewed.has(n));
    if (!paths.length) return this._notifications.notify("Every file the list shows is viewed already.");
    this.markViewed(paths, true);
    this._notifications.info(`Marked ${plural(paths.length)} viewed`, () => this.markViewed(paths, false));
  }

  clearViewed() {
    const s = this._state.get();
    const paths = s.files.map((f) => f.name).filter((n) => s.viewed.has(n));
    if (!paths.length) return this._notifications.notify("No file is marked viewed.");
    this.markViewed(paths, false);
    this._notifications.info(`Took the viewed mark off ${plural(paths.length)}`, () => this.markViewed(paths, true));
  }

  openAdjacentFile(direction: 1 | -1) {
    const s = this._state.get();
    const order = fileOrderOf(s);
    const at = order.indexOf(s.current);
    const ring = [...order.slice(at + 1), ...order.slice(0, Math.max(at, 0))];
    const pick = (direction === 1 ? ring : ring.reverse()).find((i) => stopsAt(s.files[i].name, direction, s));
    if (pick !== undefined) this._review.openFile(pick);
  }

  openNextUnviewed() {
    const s = this._state.get();
    this._openNext((name) => !s.viewed.has(name) && !isFileSetAside(name, s), "Every file the list shows is viewed.");
  }

  openNextChanged() {
    const s = this._state.get();
    const isChanged = (name: string) => s.changedSinceViewed.has(name);
    const file = s.files[s.current];
    if (file && isChanged(file.name) && this._nextAfterOpen(isChanged) === undefined)
      return this._state.set({ sinceViewed: file.name });
    this._openNext(isChanged, "No file changed since you viewed it.");
  }

  /** The first file after the open one, in the list's order and wrapping around, that `is`. */
  private _openNext(is: (name: string) => boolean, none: string) {
    const pick = this._nextAfterOpen(is);
    if (pick === undefined) return this._notifications.notify(none);
    this._review.openFile(pick);
  }

  private _nextAfterOpen(is: (name: string) => boolean) {
    const s = this._state.get();
    const order = fileOrderOf(s);
    const at = order.indexOf(s.current);
    return [...order.slice(at + 1), ...order.slice(0, at + 1)].find((i) => i !== s.current && is(s.files[i].name));
  }
}
