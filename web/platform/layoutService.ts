import { Debouncer } from "@tanstack/pacer/debouncer";
import type { QueryClient } from "@tanstack/react-query";
import { disposablePacer } from "../base/async";
import { onDom } from "../base/event";
import { Disposable } from "../base/lifecycle";
import { createServiceId } from "./instantiation";
import type { State, Style, Widths } from "./state";
import type { IStore } from "./store";

/** The store's fields this service owns: the panels, their widths, and the diff's style. */
export type LayoutSlice = Pick<
  State,
  "style" | "imageDiff" | "sidebar" | "outlineOpen" | "narrow" | "overlay" | "focusMode" | "widths"
>;
/** What is saved in nit's database, so every review and reload keeps it. */
export type SavedLayout = Widths & { style: Style; imageDiff: boolean; sidebar: boolean; outlineOpen: boolean };
type Panel = "files" | "outline";

export const DEFAULT_WIDTHS: Widths = { files: 272, outline: 248 };
/** Below this window width the file tree and the outline open over the code instead of beside it. */
export const NARROW_WINDOW_QUERY = "(max-width: 1099px)";
const MIN_PANEL_WIDTH_PX = 200;
const MAX_PANEL_WIDTH_PX = 640;
/** The diff between the panels never drops below this. */
const MIN_CODE_WIDTH_PX = 480;
/** Over the code in a narrow window, a panel leaves this much of the code to click away on. */
const OVERLAY_MARGIN_PX = 48;
/** A resize drags through hundreds of widths: the last one, this long after the drag stops, is saved. */
const SAVE_PAUSE_MS = 400;

const readStored = (key: string) => {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
};

/** The layout as the page starts: the saved one the server put in the boot script. */
export function initialLayout(): LayoutSlice {
  const saved = (globalThis as { nitLayout?: Partial<SavedLayout> | null }).nitLayout ?? {};
  // Before the layout moved to the database it lived in browser storage; read once as a fallback.
  const storedStyle: Style = readStored("nit.style") === "unified" ? "unified" : "split";
  return {
    style: saved.style ?? storedStyle,
    imageDiff: saved.imageDiff ?? false,
    sidebar: saved.sidebar ?? true,
    outlineOpen: saved.outlineOpen ?? readStored("nit.outline") !== "0",
    narrow: matchMedia(NARROW_WINDOW_QUERY).matches,
    overlay: null,
    focusMode: false,
    widths: { files: saved.files ?? DEFAULT_WIDTHS.files, outline: saved.outline ?? DEFAULT_WIDTHS.outline },
  };
}

/** Whether the file tree is on screen: beside the code, or over it in a narrow window. Never in focus mode. */
export const isFilesPanelShown = (s: LayoutSlice) => !s.focusMode && (s.narrow ? s.overlay === "files" : s.sidebar);
/** Whether the outline is on screen: beside the code, or over it in a narrow window. Never in focus mode. */
export const isOutlinePanelShown = (s: LayoutSlice) =>
  !s.focusMode && (s.narrow ? s.overlay === "outline" : s.outlineOpen);

/** The file tree, the outline and the diff's style: shown on the page at once, saved a moment later. */
export interface ILayoutService {
  /** Shows or hides a panel (toggles it without `show`). A narrow window opens it over the code, unsaved. */
  showPanel(panel: Panel, show?: boolean): void;
  /** A panel can grow until the diff between them would drop below 480px. */
  getMaxPanelWidth(panel: Panel): number;
  setPanelWidth(panel: Panel, widthPx: number): void;
  /** Also leaves a picture's pixel diff for before and after in that style. */
  setDiffStyle(style: Style): void;
  toggleDiffStyle(): void;
  /** A changed picture's pixel diff, or its before and after (toggles it without `on`). */
  showImageDiff(on?: boolean): void;
  /**
   * Focus mode, on or off (toggles it without `on`). The panels come back as they were: it hides
   * them without changing whether they are open.
   */
  setFocusMode(on?: boolean): void;
}

export const ILayoutService = createServiceId<ILayoutService>("layoutService");

/** What the service needs from the window, so a test can give its own. */
export type LayoutEnvironment = {
  /** Fires when the window crosses the narrow width. */
  narrowQuery: EventTarget & { matches: boolean };
  getWindowWidth(): number;
};

export const browserLayoutEnvironment = (): LayoutEnvironment => ({
  narrowQuery: matchMedia(NARROW_WINDOW_QUERY),
  getWindowWidth: () => window.innerWidth,
});

const toSavedLayout = (s: LayoutSlice): SavedLayout => ({
  ...s.widths,
  style: s.style,
  imageDiff: s.imageDiff,
  sidebar: s.sidebar,
  outlineOpen: s.outlineOpen,
});

export class LayoutService extends Disposable implements ILayoutService {
  private _shownLayout: SavedLayout;
  /**
   * What changed here since the last save: only that is sent, so a width another tab saved
   * meanwhile stays (the server keeps the fields a save leaves out).
   */
  private _unsaved: Partial<SavedLayout> = {};
  private readonly _saveDebouncer = this._register(
    disposablePacer(
      new Debouncer(
        () => {
          const patch = this._unsaved;
          this._unsaved = {};
          this._saveLayout(patch).then(
            () => void this._queryClient.invalidateQueries({ queryKey: ["config"] }),
            // Kept: the next change saves it again.
            () => {
              this._unsaved = { ...patch, ...this._unsaved };
            },
          );
        },
        { wait: SAVE_PAUSE_MS },
      ),
    ),
  );

  constructor(
    private readonly _state: IStore<LayoutSlice>,
    private readonly _saveLayout: (layout: Partial<SavedLayout>) => Promise<unknown>,
    private readonly _queryClient: Pick<QueryClient, "invalidateQueries">,
    private readonly _environment: LayoutEnvironment,
  ) {
    super();
    this._shownLayout = toSavedLayout(_state.get());
    // Crossing the width closes an open overlay; the saved layout is untouched, so widening brings it back.
    this._register(
      onDom(_environment.narrowQuery, "change", (event) =>
        _state.set({ narrow: (event as MediaQueryListEvent).matches, overlay: null }),
      ),
    );
    // Any change to the layout saves it, whichever action made it.
    this._register(_state.onDidChange(() => this._saveIfChanged()));
  }

  showPanel(panel: Panel, show = !(panel === "files" ? isFilesPanelShown : isOutlinePanelShown)(this._state.get())) {
    // Asking for a panel leaves focus mode: it has none.
    if (show && this._state.get().focusMode) this._state.set({ focusMode: false });
    if (this._state.get().narrow) return this._state.set({ overlay: show ? panel : null });
    this._state.set(panel === "files" ? { sidebar: show } : { outlineOpen: show });
  }

  setFocusMode(on = !this._state.get().focusMode) {
    this._state.set({ focusMode: on, overlay: null });
  }

  getMaxPanelWidth(panel: Panel) {
    const s = this._state.get();
    const windowWidth = this._environment.getWindowWidth();
    if (s.narrow) return Math.max(MIN_PANEL_WIDTH_PX, Math.min(MAX_PANEL_WIDTH_PX, windowWidth - OVERLAY_MARGIN_PX));
    const other = panel === "files" ? (s.outlineOpen ? s.widths.outline : 0) : s.sidebar ? s.widths.files : 0;
    return Math.max(MIN_PANEL_WIDTH_PX, Math.min(MAX_PANEL_WIDTH_PX, windowWidth - other - MIN_CODE_WIDTH_PX));
  }

  setPanelWidth(panel: Panel, widthPx: number) {
    this._state.set((s) => ({ widths: { ...s.widths, [panel]: Math.round(widthPx) } }));
  }

  setDiffStyle(style: Style) {
    this._state.set({ style, imageDiff: false });
  }

  toggleDiffStyle() {
    this.setDiffStyle(this._state.get().style === "split" ? "unified" : "split");
  }

  showImageDiff(on = !this._state.get().imageDiff) {
    this._state.set({ imageDiff: on });
  }

  private _saveIfChanged() {
    const layout = toSavedLayout(this._state.get());
    const changed = Object.entries(layout).filter(
      ([key, value]) => this._shownLayout[key as keyof SavedLayout] !== value,
    );
    if (!changed.length) return;
    this._shownLayout = layout;
    this._unsaved = { ...this._unsaved, ...Object.fromEntries(changed) };
    this._saveDebouncer.maybeExecute();
  }
}
