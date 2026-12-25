import { disposableTimeout, RunOnceScheduler } from "../base/async";
import { onDom } from "../base/event";
import { Disposable, MutableDisposable } from "../base/lifecycle";
import type { api } from "./api";
import { createServiceId } from "./instantiation";
import { rows } from "./lines";
import type { INotificationService } from "./notificationService";
import { currentFileOf, type IReviewService } from "./reviewService";
import type { State } from "./state";
import type { IStore } from "./store";
import type { Side, Symbol as Sym } from "./types";

/** The store's fields this service owns (the peek, a file opened outside the review, search), and what it reads. */
export type NavigationSlice = Pick<
  State,
  | "browse"
  | "peek"
  | "cursor"
  | "quietCursor"
  | "anchor"
  | "focused"
  | "files"
  | "current"
  | "fullFiles"
  | "searchOpen"
  | "search"
  | "palette"
  | "overlay"
  | "settingsOpen"
  | "settingsPage"
  | "reviewOpen"
  | "prOpen"
  | "agentOpen"
>;

/** A screen or a panel over the review that is a place of its own: in the address, and in history. */
type Panel = "settings" | "review" | "pr" | "ai";
type Panels = Pick<NavigationSlice, "settingsOpen" | "settingsPage" | "reviewOpen" | "prOpen" | "agentOpen">;

/** The one shown, the topmost when several are open. */
const panelOf = (s: Panels): Panel | null =>
  s.settingsOpen ? "settings" : s.reviewOpen ? "review" : s.prOpen ? "pr" : s.agentOpen ? "ai" : null;

/** The panel and, in Settings, its page, as one word: a change of it is a move to another place. */
const panelKey = (s: Panels) => {
  const panel = panelOf(s);
  return panel === "settings" ? `settings/${s.settingsPage}` : panel;
};

/** The store with exactly `panel` open, at `page` when it is Settings. */
const withPanel = (panel: string | null, page: string | null) => ({
  settingsOpen: panel === "settings",
  reviewOpen: panel === "review",
  prOpen: panel === "pr",
  agentOpen: panel === "ai",
  ...(panel === "settings" && page ? { settingsPage: page } : {}),
});

/** No panel open. */
export const NO_PANEL = { settingsOpen: false, reviewOpen: false, prOpen: false, agentOpen: false };

/** What a history entry remembers: how deep it is, and for one a panel made, where the panel opened from. */
type Entry = { depth?: number; under?: number; from?: string };

/** Symbols that contain a line, outermost first. */
export function enclosingSymbolsOf(symbols: Sym[] | null | undefined, line: number) {
  return (symbols ?? [])
    .filter((s) => s.line <= line && line <= s.endLine)
    .sort((a, b) => a.line - b.line || b.endLine - a.endLine);
}

/**
 * Where you are, and getting elsewhere: the URL says where you are (a reload or a shared link
 * opens there), browser history is the back stack (⌘[), and a jump to a line or a place outside
 * the review leaves an entry to come back to. Settings and its pages, the review sheet, the pull
 * request and the AI panel are places too: opening one adds an entry, so Back
 * closes it and Forward opens it again. Lookups (the peek) are the lookup service's.
 */
export interface INavigationService {
  /** Puts you where the URL says: on load, and on Back/Forward. */
  applyUrl(): Promise<void>;
  /** ⌘[ is the browser's Back, so both survive a reload; it never leaves nit. */
  goBack(): void;
  /** Whether there is somewhere to go back to: a jump made in nit, or a file opened outside the review. */
  readonly canGoBack: boolean;
  /** Opens the file you're on, at your line, in your editor (the editor command in settings). */
  openInEditor(): Promise<void>;
  /** The search screen is a place too: Back from a result you opened returns to it. */
  openSearch(): void;
  closeSearch(): void;
  /** Goes to a file of the review; Back returns to where you were. */
  goToFile(index: number): void;
  /** Goes to a line on either side of a file in the review (a removed line is on the old side). */
  goToLine(index: number, side: Side, line: number): Promise<void>;
  /** Moves to a location: in the review's diff when the file is part of it, else read-only. */
  openLocation(location: { path: string; line: number; side?: Side }): void;
  /** Outline click: go to the symbol in the code, unfolding the file if it's outside the changes. */
  revealSymbol(symbol: Sym, side: Side, changedLine?: number): Promise<void>;
}

export const INavigationService = createServiceId<INavigationService>("navigationService");

/** What the service asks of nit's server. */
export type NavigationApi = Pick<typeof api, "openInEditor">;

/** The browser's address and history, so a test can give its own. */
export type NavigationEnvironment = {
  location: Pick<globalThis.Location, "pathname" | "search" | "href">;
  history: Pick<History, "state" | "replaceState" | "pushState" | "back" | "go">;
  /** Where Back and Forward are heard (the window). */
  target: EventTarget;
};

export const browserNavigationEnvironment = (): NavigationEnvironment => ({
  location,
  history,
  target: window,
});

// ?file=a/b.ts&line=42 (&side=old for a removed line, &whole for the full file), or
// ?open=c/d.ts&line=7 for a file outside the review, ?search=text(&regex&case) for the search
// screen; &panel=settings&page=ai (or review, pr, ai) for what is open over it. Other
// parameters (?debug) are kept.
const URL_KEYS = ["file", "open", "line", "side", "whole", "search", "regex", "case", "panel", "page"];
/** Cursor moves are written to the URL together, so j/k stays cheap. */
const URL_WRITE_DELAY_MS = 120;
/** The longest a closed panel's way back takes. */
const RETURN_WITHIN_MS = 1000;

export class NavigationService extends Disposable implements INavigationService {
  private _isApplyingUrl = false;
  /** The URL has been read once: until then the store isn't where you are, and nothing is written. */
  private _isReady = false;
  private _panelKey: string | null = null;
  /** A closed panel is on its way back to the entry it opened from, at this depth. */
  private _returningTo: number | null = null;
  private readonly _returnExpected = this._register(new MutableDisposable());
  private readonly _urlWriteScheduler = this._register(
    new RunOnceScheduler(() => this._writeUrl(), URL_WRITE_DELAY_MS),
  );

  constructor(
    private readonly _state: IStore<NavigationSlice>,
    private readonly _review: Pick<IReviewService, "openFile" | "showWholeFile">,
    private readonly _api: NavigationApi,
    private readonly _notifications: INotificationService,
    private readonly _environment: NavigationEnvironment,
  ) {
    super();
    // The first change in a while schedules the write; the ones after it ride along.
    this._register(
      _state.onDidChange(() => {
        this._panelMoved();
        if (!this._urlWriteScheduler.isScheduled) this._urlWriteScheduler.schedule();
      }),
    );
    this._register(onDom(_environment.target, "popstate", () => this._historyMoved()));
  }

  applyUrl() {
    return this._applyUrl(false);
  }

  /**
   * Back or Forward. The way back a closed panel asked for is only its entry leaving: what is on
   * screen is right already, and a jump made as it closed (a comment picked in it) is a place of
   * its own, over the one the panel opened from.
   */
  private _historyMoved() {
    this._returnExpected.clear();
    const returned = this._returningTo !== null && this._historyDepth() === this._returningTo;
    this._returningTo = null;
    if (!returned) return void this._applyUrl(true);
    this._urlWriteScheduler.cancel();
    const { history, location } = this._environment;
    const place = this._placeUrl();
    if (place !== `${location.pathname}${location.search}`)
      history.pushState({ depth: this._historyDepth() + 1 } satisfies Entry, "", place);
  }

  /** `isFromHistory`: Back or Forward, where an entry with no panel closes the one that is open. */
  private async _applyUrl(isFromHistory: boolean) {
    const q = new URLSearchParams(this._environment.location.search);
    const line = Number(q.get("line")) || 0;
    const open = q.get("open");
    const file = q.get("file");
    const panel = q.get("panel");
    this._isApplyingUrl = true;
    try {
      // On load a panel something else opened (a job under way) is left as it is.
      if (panel || isFromHistory) this._state.set(withPanel(panel, q.get("page")));
      if (q.has("search")) {
        this._state.set({
          searchOpen: true,
          search: { query: q.get("search") ?? "", regex: q.has("regex"), caseSensitive: q.has("case") },
        });
        return;
      }
      if (this._state.get().searchOpen) this._state.set({ searchOpen: false });
      if (open) {
        this._state.set({ browse: { path: open, line: line || 1, lines: 0 }, peek: null, anchor: null, focused: null });
        return;
      }
      const index = file ? this._state.get().files.findIndex((f) => f.name === file) : -1;
      if (index === -1) return void (this._state.get().browse && this._state.set({ browse: null, peek: null }));
      this._review.openFile(index);
      if (q.has("whole")) await this._review.showWholeFile(file as string, true);
      if (line) await this._goToLine(index, q.get("side") === "old" ? "deletions" : "additions", line, false);
    } finally {
      this._isApplyingUrl = false;
      this._isReady = true;
      this._panelKey = panelKey(this._state.get());
    }
  }

  /**
   * A panel opened, closed, or gave way to another (or Settings to another page). Opening adds a
   * history entry over the one you were on. Closing goes back to that one, when nothing moved
   * underneath meanwhile; else it only takes the panel out of the address.
   */
  private _panelMoved() {
    const next = panelKey(this._state.get());
    if (next === this._panelKey) return;
    const previous = this._panelKey;
    this._panelKey = next;
    if (this._isApplyingUrl || !this._isReady) return;
    this._urlWriteScheduler.cancel();
    const { history } = this._environment;
    const entry = (history.state ?? {}) as Entry;
    const depth = entry.depth ?? 0;
    const place = this._placeUrl(false);
    if (next) {
      const from = previous && entry.from !== undefined ? entry.from : place;
      const under = previous && entry.under !== undefined ? entry.under : depth;
      if (!previous) history.replaceState(history.state, "", place);
      history.pushState({ depth: depth + 1, under, from } satisfies Entry, "", this._placeUrl());
    } else if (entry.under !== undefined && depth > entry.under && entry.from === place) {
      this._returningTo = entry.under;
      // The browser may drop it (another page is loading): the next Back is then yours.
      this._returnExpected.value = disposableTimeout(() => {
        this._returningTo = null;
      }, RETURN_WITHIN_MS);
      history.go(entry.under - depth);
    } else {
      history.replaceState({ depth } satisfies Entry, "", place);
    }
  }

  get canGoBack() {
    return this._historyDepth() > 0 || this._state.get().browse !== null;
  }

  goBack() {
    if (this._historyDepth() > 0) this._environment.history.back();
    else if (this._state.get().browse) this._state.set({ browse: null, peek: null });
  }

  async openInEditor() {
    const s = this._state.get();
    const file = currentFileOf(s);
    // A removed line isn't in your copy of the file: open it at the top.
    const at = s.browse
      ? { path: s.browse.path, line: s.browse.line }
      : file
        ? { path: file.name, line: s.cursor?.side === "additions" ? s.cursor.line : 1 }
        : null;
    if (!at) return;
    try {
      await this._api.openInEditor(at.path, at.line);
    } catch (error) {
      this._notifications.error(error instanceof Error ? error.message : "Couldn't open your editor.");
    }
  }

  openSearch() {
    if (this._state.get().searchOpen) return;
    this._pushHistoryEntry();
    this._state.set({ searchOpen: true, palette: null, peek: null });
  }

  closeSearch() {
    if (!this._state.get().searchOpen) return;
    if (this._historyDepth() > 0) this._environment.history.back();
    else this._state.set({ searchOpen: false });
  }

  goToLine(index: number, side: Side, line: number) {
    return this._goToLine(index, side, line);
  }

  openLocation(location: { path: string; line: number; side?: Side }) {
    // A declaration the change removed is on the old side of its file, under its base name.
    if (location.side === "deletions") {
      const index = this._state.get().files.findIndex((f) => (f.prevName ?? f.name) === location.path);
      if (index !== -1) void this._goToLine(index, "deletions", location.line);
      return;
    }
    const index = this._state.get().files.findIndex((f) => f.name === location.path);
    if (index !== -1) return void this._goToLine(index, "additions", location.line);
    this._pushHistoryEntry();
    this._state.set({
      browse: { path: location.path, line: location.line, lines: 0 },
      peek: null,
      anchor: null,
      focused: null,
      searchOpen: false,
    });
  }

  async revealSymbol(symbol: Sym, side: Side, changedLine?: number) {
    const line = changedLine ?? symbol.nameLine;
    if (this._state.get().overlay === "outline") this._state.set({ overlay: null });
    const { browse, current, files } = this._state.get();
    if (browse) return this._state.set({ ...NO_PANEL, searchOpen: false, browse: { ...browse, line } });
    if (files[current]) await this._goToLine(current, side, line);
  }

  goToFile(index: number) {
    this._pushHistoryEntry();
    void this._review.openFile(index);
  }

  /** Puts the cursor on a line of a file in this review, showing the whole file if the line is folded away. */
  private async _goToLine(index: number, side: Side, line: number, isRecorded = true) {
    if (!this._state.get().files[index]) return;
    if (isRecorded) this._pushHistoryEntry();
    const opening = this._review.openFile(index); // also leaves a file opened outside the review
    if (opening) await opening;
    const s = this._state.get();
    const path = s.files[index].name;
    const isVisible = rows(s.files[index], s.fullFiles.has(path)).some((x) => x.side === side && x.line === line);
    if (!isVisible && side === "additions") await this._review.showWholeFile(path, true);
    this._state.set({ cursor: { side, line }, anchor: null, peek: null, focused: null });
  }

  private _historyDepth() {
    return (this._environment.history.state as { depth?: number } | null)?.depth ?? 0;
  }

  /** Before a jump: the current entry keeps where you were, and a new entry takes the jump. */
  private _pushHistoryEntry() {
    // A jump closes what is over the review: a panel, or a narrow window's file list or outline. A
    // panel closing now is on its way back to where it opened, and the entry is made there
    // (`_historyMoved`): one made here would be gone back from.
    this._state.set({ ...NO_PANEL, overlay: null });
    if (this._returningTo !== null) return;
    this._writeUrl();
    this._environment.history.pushState({ depth: this._historyDepth() + 1 }, "", this._environment.location.href);
  }

  /** Rewrites the current history entry with where you are. */
  private _writeUrl() {
    this._urlWriteScheduler.cancel();
    if (this._isApplyingUrl || this._returningTo !== null) return;
    // With no file there is no place to write, only a panel to put in the address or take out.
    const s = this._state.get();
    const hasPanel = panelOf(s) !== null || new URLSearchParams(this._environment.location.search).has("panel");
    if (!s.files.length && !(this._isReady && hasPanel)) return;
    const url = this._placeUrl();
    const { pathname, search } = this._environment.location;
    if (url !== `${pathname}${search}`)
      this._environment.history.replaceState(this._environment.history.state, "", url);
  }

  private _placeUrl(isWithPanel = true) {
    const s = this._state.get();
    const file = currentFileOf(s);
    const q = new URLSearchParams(this._environment.location.search);
    for (const key of URL_KEYS) q.delete(key);
    if (s.searchOpen) {
      q.set("search", s.search.query);
      if (s.search.regex) q.set("regex", "");
      if (s.search.caseSensitive) q.set("case", "");
    } else if (s.browse) {
      q.set("open", s.browse.path);
      q.set("line", String(s.browse.line));
    } else if (file) {
      q.set("file", file.name);
      // A cursor that isn't drawn is no place to come back to.
      const cursor = s.cursor === s.quietCursor ? null : s.cursor;
      if (cursor) q.set("line", String(cursor.line));
      if (cursor?.side === "deletions") q.set("side", "old");
      if (s.fullFiles.has(file.name)) q.set("whole", "");
    }
    const panel = isWithPanel ? panelOf(s) : null;
    if (panel) q.set("panel", panel);
    if (panel === "settings") q.set("page", s.settingsPage);
    // Bare flags (?whole, ?debug), and paths with readable slashes.
    const search = q
      .toString()
      .replace(/=(&|$)/g, "$1")
      .replaceAll("%2F", "/");
    return `${this._environment.location.pathname}${search ? `?${search}` : ""}`;
  }
}
