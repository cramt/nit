import {
  type ColorMode,
  type ColorScheme,
  createThemeCatalog,
  createThemeController,
  type ThemeCatalog,
  type ThemeController,
  type ThemeLike,
  type ThemeSelection,
} from "@pierre/theming";
import { colorUtils, normalizeThemeColors } from "@pierre/theming/color";
import { useThemeController } from "@pierre/theming/react";
import { themes } from "@pierre/theming/themes";
import { flushSync } from "react-dom";
import { scheduleAtNextFrame } from "../base/async";
import { Emitter, type Event } from "../base/event";
import { Disposable, toDisposable } from "../base/lifecycle";
import { createServiceId } from "./instantiation";
import type { INotificationService } from "./notificationService";
import { useService } from "./useService";

/**
 * Themes come from Pierre's theming kit: every Pierre and Shiki theme (Night Owl, GitHub, …),
 * a light and a dark pick, and a mode. The code takes the theme's syntax colours; the app's
 * surfaces are derived from its editor colours. Vesper and Night Owl Light are the defaults;
 * Pierre Dark and Light keep nit's own tuned tokens. The choice is saved in nit's database, not the browser, so every review shares it.
 */
export interface IThemeService {
  /** Pierre's controller: `useTheme` reads it. */
  readonly controller: ThemeController;
  readonly catalog: ThemeCatalog;
  /** Why nit refused the last theme or mode, until a save goes through; Settings shows it by the row. */
  readonly refusal: string | undefined;
  readonly onDidChangeRefusal: Event<void>;
  selectTheme(scheme: ColorScheme, name: string): Promise<void>;
  selectColorMode(mode: ColorMode): Promise<void>;
  /** A theme chosen in another tab or another repo's nit: switch to it, without saving it again. */
  applySharedTheme(value: unknown): void;
}

export const IThemeService = createServiceId<IThemeService>("themeService");

/** A theme's derived surface colours, kept with the choice so the next load paints them before any script. */
type ChromeVars = { name: string; values: Record<string, string> } | null;
export type SavedTheme = ThemeSelection & { vars?: Partial<Record<ColorScheme, ChromeVars>> };

/** What the service needs from the page, so a test can give its own. */
export type ThemeEnvironment = {
  root: Pick<HTMLElement, "dataset" | "style" | "offsetWidth">;
  /** Runs `update` in a view transition and says when it's done; null where the browser has none or motion is reduced. */
  startViewTransition(update: () => void): { finished: Promise<unknown> } | null;
};

export const browserThemeEnvironment = (): ThemeEnvironment => ({
  root: document.documentElement,
  startViewTransition: (update) =>
    typeof document.startViewTransition === "function" && !matchMedia("(prefers-reduced-motion: reduce)").matches
      ? document.startViewTransition(update)
      : null,
});

/** nit's own tuned tokens: no derived colours for these. */
const NATIVE_THEMES = new Set(["pierre-dark", "pierre-light"]);
const SCHEMES = ["light", "dark"] as const;

export const themeNameFor = (selection: ThemeSelection, scheme: ColorScheme) =>
  scheme === "dark" ? selection.darkThemeName : selection.lightThemeName;

const toSelection = ({ mode, lightThemeName, darkThemeName }: ThemeSelection): ThemeSelection => ({
  mode,
  lightThemeName,
  darkThemeName,
});

/** The text contrast a colour needs on a surface to read (WCAG's for large and bold text). */
const MIN_LEGIBLE_RATIO = 3;

/**
 * The first colour that reads on every one of these surfaces, as it shows there: a translucent one
 * is laid over the first surface and used opaque. None legible is undefined.
 */
function legibleOn(candidates: (string | undefined)[], surfaces: string[]) {
  for (const candidate of candidates) {
    if (!candidate) continue;
    const shown = colorUtils.compositeOverBg(candidate, surfaces[0]) ?? candidate;
    const shownLuminance = colorUtils.relativeLuminance(shown);
    if (shownLuminance == null) continue;
    const isLegible = surfaces.every((surface) => {
      const surfaceLuminance = colorUtils.relativeLuminance(
        colorUtils.compositeOverBg(surface, surfaces[0]) ?? surface,
      );
      return (
        surfaceLuminance == null || colorUtils.contrastRatio(shownLuminance, surfaceLuminance) >= MIN_LEGIBLE_RATIO
      );
    });
    if (isLegible) return shown;
  }
  return undefined;
}

const luminance = (color: string) => colorUtils.relativeLuminance(color) ?? 0;
const contrast = (a: string, b: string) => colorUtils.contrastRatio(luminance(a), luminance(b));
/** Six-digit hex of an opaque colour. */
const hex = (color: string) => colorUtils.compositeOverBg(color, "#000000") ?? color;
/** `color` with a `share` (0 to 1) of `toward` laid over it. */
function blend(color: string, toward: string, share: number) {
  const alpha = Math.round(share * 255)
    .toString(16)
    .padStart(2, "0");
  return colorUtils.compositeOverBg(`${hex(toward)}${alpha}`, color) ?? color;
}
/** `color`, moved toward `toward` only as far as it takes to reach `min`:1 on every surface. */
function until(color: string, toward: string, surfaces: string[], min: number) {
  for (let share = 0; share < 1; share += 0.05) {
    const next = share ? blend(color, toward, share) : color;
    if (surfaces.every((surface) => contrast(next, surface) >= min)) return next;
  }
  return hex(toward);
}
const weakestOn = (color: string, surfaces: string[]) => Math.min(...surfaces.map((s) => contrast(color, s)));

/** The quietest text reads at this on every panel; each tier above is this much clearer than the one below. */
const QUIET_TEXT_RATIO = 4;
const TIER_STEP = 1.3;
/** Text on a tint or a filled accent. */
const LABEL_RATIO = 4.5;
/** A tint is this share of its colour over the surface (tokens.css). */
const TINT_SHARE = 0.16;

/**
 * nit's surface, text and colour tokens from a theme's editor colours (the approach diffshub uses).
 * Hover, selected, lines and fields are not here: they are washes over whatever is behind them
 * (tokens.css), so they show on every one of these surfaces.
 */
export function deriveChromeVars(theme: ThemeLike): Record<string, string> {
  const c = normalizeThemeColors(theme).colors ?? {};
  const raw = theme.colors ?? {};
  const bg = hex(c["editor.background"] ?? theme.bg ?? "#000");
  const sideBar = hex(colorUtils.compositeOverBg(c["sideBar.background"] ?? bg, bg) ?? bg);
  // A side bar of the other scheme (Slack Ochin's is dark beside a white editor) can't share one
  // text colour with the code: nit's panels then take the editor's side.
  const side = colorUtils.isDarkSurface(sideBar) === colorUtils.isDarkSurface(bg) ? sideBar : bg;
  // The editor's text before the side bar's: a theme may keep its side bar soft (Night Owl's
  // is 6.8:1), and nit's text and icons can be no clearer than this colour.
  const fg = hex(
    colorUtils.pickReadableForeground(side, [raw["editor.foreground"], theme.fg, raw["sideBar.foreground"]]) ?? "#888",
  );
  const strongest = colorUtils.isDarkSurface(bg) ? "#ffffff" : "#000000";
  const canvas = colorUtils.surfacesMatch(side, bg) ? blend(bg, fg, 0.03) : side;
  const surface = blend(bg, fg, 0.06);
  const panels = [bg, canvas, surface];
  // Three tiers of text that stay three: the quiet one reads on every panel, and each tier above
  // is clearly stronger. A theme whose own text is soft (Solarized's is 3.6:1 on its side bar)
  // gets the tiers built upward from it, in its own hue; its code keeps the theme's colour.
  const quiet = until(hex(colorUtils.deriveMutedFg(fg, bg)), strongest, panels, QUIET_TEXT_RATIO);
  const middle = until(blend(fg, quiet, 0.5), strongest, panels, weakestOn(quiet, panels) * TIER_STEP);
  const ink = until(fg, strongest, panels, weakestOn(middle, panels) * TIER_STEP);
  const tintsOf = (color: string) => panels.map((panel) => blend(panel, color, TINT_SHARE));
  const out: Record<string, string> = {
    "--page": bg,
    "--canvas": canvas,
    "--surface": surface,
    // What floats: a step above a card in a dark theme, the page itself in a light one.
    "--overlay": colorUtils.isDarkSurface(bg) ? blend(bg, fg, 0.1) : bg,
    "--ink": ink,
    "--ink-2": middle,
    "--ink-3": quiet,
  };
  // Focus borders are often too dark to read (Night Owl's is navy); take the theme's first
  // accent-like colour that is legible on the editor background.
  const picked = colorUtils.pickReadableForeground(bg, [
    c["list.focusOutline"],
    c.focusBorder,
    c["textLink.foreground"],
    c["button.background"],
    c["terminal.ansiBlue"],
  ]);
  // Used opaque, like the git colours below: Night Owl's focus outline is its purple at 80%.
  const accent = picked ? hex(/^#[0-9a-f]{8}$/i.test(picked) ? picked.slice(0, 7) : picked) : undefined;
  if (accent) {
    // A filled accent carries white where white reads on it, dark text where the accent is
    // light (Nord's), and otherwise deepens until white reads.
    const isLight = contrast("#ffffff", accent) < LABEL_RATIO && contrast("#000000", accent) >= 7;
    const solid = isLight ? accent : until(accent, "#000000", ["#ffffff"], LABEL_RATIO);
    Object.assign(out, {
      "--accent": accent,
      "--accent-ink": until(accent, ink, tintsOf(accent), LABEL_RATIO),
      "--accent-solid": solid,
      "--on-accent": isLight ? "#0b0d12" : "#ffffff",
    });
  }
  // Added, removed and changed, from the theme's git colours where they read on both the code and
  // the side panel, else its terminal's (never the "bright" ones, which are greys in Solarized);
  // none legible keeps nit's own. A translucent colour is
  // judged as it shows (Night Owl's removed red is #EF535090: 2.3:1 on its navy once its alpha
  // applies), and used opaque, so text, marks and tints all read.
  for (const [name, key, ansi] of [
    ["green", "added", "Green"],
    ["red", "deleted", "Red"],
    ["orange", "modified", "Yellow"],
  ] as const) {
    const color = legibleOn([c[`gitDecoration.${key}ResourceForeground`], c[`terminal.ansi${ansi}`]], [bg, side]);
    // The colour for marks and figures; a clearer one of the same hue for text on its tint.
    if (color)
      Object.assign(out, {
        [`--${name}`]: color,
        [`--${name}-ink`]: until(hex(color), ink, tintsOf(color), LABEL_RATIO),
      });
  }
  // The outline's symbol kinds, as a theme's own symbol icons colour them where it has them, else
  // its git and terminal colours: the first that reads on the side panel; none keeps nit's own.
  // (Never a terminal's "bright" colours: Solarized's are its grey base tones.)
  const onSide = (candidates: (string | undefined)[]) => legibleOn(candidates, [side]);
  for (const [name, candidates] of [
    ["function", [c["symbolIcon.functionForeground"], c["symbolIcon.methodForeground"], c["terminal.ansiMagenta"]]],
    [
      "type",
      [c["symbolIcon.interfaceForeground"], c["symbolIcon.typeParameterForeground"], accent, c["terminal.ansiBlue"]],
    ],
    [
      "class",
      [c["symbolIcon.classForeground"], c["gitDecoration.modifiedResourceForeground"], c["terminal.ansiYellow"]],
    ],
    [
      "variable",
      [c["symbolIcon.variableForeground"], c["gitDecoration.addedResourceForeground"], c["terminal.ansiGreen"]],
    ],
  ] as const) {
    const color = onSide([...candidates]);
    if (color) out[`--symbol-${name}`] = color;
  }
  return out;
}

export class ThemeService extends Disposable implements IThemeService {
  readonly catalog = createThemeCatalog({
    themes,
    defaultLightThemeName: "night-owl-light",
    defaultDarkThemeName: "vesper",
  });
  readonly controller: ThemeController;

  private readonly _onDidChangeRefusal = this._register(new Emitter<void>());
  readonly onDidChangeRefusal = this._onDidChangeRefusal.event;

  private readonly _chromeVarsByScheme: Partial<Record<ColorScheme, ChromeVars>>;
  /** Set while a theme from elsewhere is applied: it's already saved, that's how it got here. */
  private _isApplyingShared = false;
  private _refusal: string | undefined;
  /** The selection nit last took, put back when a save is refused. */
  private _lastSavedSelection: ThemeSelection;
  /** Counts saves, so only the newest one's answer decides. */
  private _saveCount = 0;
  /** The page properties this service set last, cleared before the next set. */
  private _appliedProperties: string[] = [];

  constructor(
    private readonly _notifications: INotificationService,
    private readonly _saveTheme: (theme: SavedTheme) => Promise<unknown>,
    private readonly _saved: SavedTheme | null,
    private readonly _environment: ThemeEnvironment,
  ) {
    super();
    this._chromeVarsByScheme = { ..._saved?.vars };
    this.controller = createThemeController({
      catalog: this.catalog,
      defaultMode: "system",
      preloadInactive: true, // switching light/dark is instant
      persistence: {
        load: () => (_saved ? toSelection(_saved) : null),
        save: (selection) => this._persist(selection),
      },
    });
    this._register(toDisposable(() => this.controller.destroy()));
    this._lastSavedSelection = toSelection(this.controller.getState());
    this._applyToPage();
    this._register(toDisposable(this.controller.subscribe(() => this._applyToPage())));
  }

  get refusal() {
    return this._refusal;
  }

  selectTheme(scheme: ColorScheme, name: string) {
    return this._switchTheme(() => this.controller.setThemeNameForScheme(scheme, name), name);
  }

  selectColorMode(mode: ColorMode) {
    return this._switchTheme(() => this.controller.setColorMode(mode));
  }

  applySharedTheme(value: unknown) {
    const next = value as Partial<ThemeSelection> | null;
    if (!next?.mode || !next.lightThemeName || !next.darkThemeName) return;
    const now = this.controller.getState();
    if (
      now.mode === next.mode &&
      now.lightThemeName === next.lightThemeName &&
      now.darkThemeName === next.darkThemeName
    )
      return;
    const { mode, lightThemeName, darkThemeName } = next as ThemeSelection;
    const themeToLoad = themeNameFor({ mode, lightThemeName, darkThemeName }, now.resolvedColorScheme);
    void this._switchTheme(() => {
      this._isApplyingShared = true;
      try {
        if (now.mode !== mode) this.controller.setColorMode(mode);
        if (now.lightThemeName !== lightThemeName) this.controller.setThemeNameForScheme("light", lightThemeName);
        if (now.darkThemeName !== darkThemeName) this.controller.setThemeNameForScheme("dark", darkThemeName);
      } finally {
        this._isApplyingShared = false;
      }
    }, themeToLoad);
  }

  private _markRefused(reason: string | undefined) {
    this._refusal = reason;
    this._onDidChangeRefusal.fire();
  }

  /**
   * Saves the choice. A save nit refuses puts back the selection it last took, without saving that
   * again, and keeps the reason: by Mode and Theme in Settings, or as a toast when nothing shows it.
   */
  private _persist(state: ThemeSelection) {
    if (this._isApplyingShared) return;
    const selection = toSelection(state);
    const saveNumber = ++this._saveCount;
    this._saveTheme({ ...selection, vars: this._chromeVarsByScheme }).then(
      () => {
        this._lastSavedSelection = selection;
        this._markRefused(undefined);
      },
      (error) => {
        if (saveNumber !== this._saveCount) return; // a newer choice is on its way; its answer decides
        const reason = error instanceof Error ? error.message : "nit didn't take that theme.";
        this._markRefused(reason);
        this.applySharedTheme(this._lastSavedSelection);
        // Settings shows the reason by its rows while it's open; otherwise a toast says it.
        if (!this._onDidChangeRefusal.hasListeners) this._notifications.error(`Couldn't save the theme: ${reason}`);
      },
    );
  }

  /**
   * Changes the theme in one step: a newly picked theme loads first, then the whole page switches
   * at once, crossfaded where the browser has view transitions. Colour transitions are off for
   * that frame, so no control fades on its own schedule while the rest snaps.
   */
  private async _switchTheme(change: () => void, themeToLoad?: string) {
    if (themeToLoad) await this.controller.resolver.resolveTheme(themeToLoad).catch(() => {});
    const root = this._environment.root;
    const update = () => {
      root.dataset.themeSwitch = "";
      flushSync(change); // React's part of the page changes inside this frame too
      void root.offsetWidth; // the new colours apply while transitions are still off
      scheduleAtNextFrame(() => scheduleAtNextFrame(() => delete root.dataset.themeSwitch));
    };
    const transition = this._environment.startViewTransition(update);
    if (!transition) return update();
    await transition.finished.catch(() => {});
  }

  private _applyToPage() {
    const state = this.controller.getState();
    const root = this._environment.root;
    root.dataset.scheme = state.resolvedColorScheme;
    root.style.colorScheme = state.resolvedColorScheme;

    // Remember the derived colours of both picks so the next load paints them before any JS.
    let isChanged = false;
    for (const scheme of SCHEMES) {
      const name = themeNameFor(state, scheme);
      const resolved = this.controller.resolver.getResolvedTheme(name);
      if (!NATIVE_THEMES.has(name) && !resolved) continue; // still loading: keep what's showing
      const next: ChromeVars =
        NATIVE_THEMES.has(name) || !resolved ? null : { name, values: deriveChromeVars(resolved) };
      if (JSON.stringify(next) !== JSON.stringify(this._chromeVarsByScheme[scheme] ?? null)) {
        this._chromeVarsByScheme[scheme] = next;
        isChanged = true;
      }
    }

    const active = this._chromeVarsByScheme[state.resolvedColorScheme];
    const values = active && active.name === themeNameFor(state, state.resolvedColorScheme) ? active.values : null;
    // The boot script may have set properties too; clear every token this service can set.
    for (const key of new Set([
      ...this._appliedProperties,
      ...Object.keys(values ?? {}),
      ...Object.keys(this._saved?.vars?.dark?.values ?? {}),
      ...Object.keys(this._saved?.vars?.light?.values ?? {}),
    ]))
      root.style.removeProperty(key);
    this._appliedProperties = [];
    for (const [key, value] of Object.entries(values ?? {})) {
      root.style.setProperty(key, value);
      this._appliedProperties.push(key);
    }
    if (isChanged) this._persist(state);
  }
}

/** The theme as it stands, re-read whenever it changes. */
export const useTheme = () => useThemeController(useService(IThemeService).controller);
