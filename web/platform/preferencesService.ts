import { Debouncer } from "@tanstack/pacer/debouncer";
import type { QueryClient } from "@tanstack/react-query";
import { disposablePacer } from "../base/async";
import { Emitter, type Event } from "../base/event";
import { Disposable } from "../base/lifecycle";
import { createServiceId } from "./instantiation";
import type { INotificationService } from "./notificationService";
import type { State } from "./state";
import type { IStore } from "./store";
import { DEFAULT_PREFS, type Prefs } from "./types";
import { useEvent, useService } from "./useService";

/** The store's fields this service owns (`prefs`), and what it reads (`settingsOpen`). */
export type PreferencesSlice = Pick<State, "prefs" | "settingsOpen">;

/** Your preferences as the page starts: the saved ones the server put in the boot script. */
export const initialPreferences = (): Prefs => ({
  ...DEFAULT_PREFS,
  ...(globalThis as { nitPrefs?: Partial<Prefs> | null }).nitPrefs,
});

/** What the diff leaves out, as the server names it (Settings → Diff → Hide). */
export const hiddenChangeKindsOf = (prefs: Prefs) =>
  [
    prefs.hideWhitespace && "space",
    prefs.hideLayout && "layout",
    prefs.hideTrailingCommas && "commas",
    prefs.hideImportOrder && "imports",
  ].filter((kind): kind is string => !!kind);

/** A save nit refused: why, and the value it was sent, which Try again sends again. */
export type Refusal = { reason: string; sent: unknown };

/**
 * Your preferences (the settings screen), saved for every review. A change shows on the page at
 * once and is saved after a pause, each preference on its own; a save nit refuses puts that one
 * back and keeps the reason.
 */
export interface IPreferencesService {
  /** What the diff leaves out changed: the review must be read again. */
  readonly onDidChangeHiddenChanges: Event<void>;
  readonly onDidChangeRefusal: Event<void>;
  /** Why this preference's last save was refused, and the value it sent, until a save of it goes through. */
  getRefusal(key: keyof Prefs): Refusal | undefined;
  updatePreferences(patch: Partial<Prefs>): void;
  /**
   * Preferences saved in another tab or another repo's nit, as they stand now. An edit made here
   * that's still being saved wins: it's the newer one, and its own echo arrives right after.
   */
  applySharedPreferences(prefs: Prefs): void;
}

export const IPreferencesService = createServiceId<IPreferencesService>("preferencesService");

/** A stepper held down sends one save, not twenty. */
const SAVE_PAUSE_MS = 300;

export class PreferencesService extends Disposable implements IPreferencesService {
  private readonly _onDidChangeHiddenChanges = this._register(new Emitter<void>());
  readonly onDidChangeHiddenChanges = this._onDidChangeHiddenChanges.event;
  private readonly _onDidChangeRefusal = this._register(new Emitter<void>());
  readonly onDidChangeRefusal = this._onDidChangeRefusal.event;

  private readonly _refusalByKey: Partial<Record<keyof Prefs, Refusal>> = {};
  /** The last value nit took, per preference: what a refusal puts back. */
  private readonly _savedValueByKey: Partial<Prefs> = {};
  /**
   * The pause before each preference is saved. Pacer's plain Debouncer, with the save outside it:
   * an AsyncDebouncer clears the waiting call when an older save is answered, so an edit made
   * just before that answer was lost.
   */
  private readonly _saveDebouncersByKey: Partial<Record<keyof Prefs, Debouncer<() => void>>> = {};
  /** Saves sent or waiting, per preference: while any are, a shared echo doesn't overwrite the page. */
  private readonly _pendingSavesByKey = new Map<keyof Prefs, number>();

  constructor(
    private readonly _state: IStore<PreferencesSlice>,
    private readonly _savePreferences: (patch: Partial<Prefs>) => Promise<unknown>,
    private readonly _notifications: INotificationService,
    private readonly _queryClient: Pick<QueryClient, "invalidateQueries">,
  ) {
    super();
  }

  getRefusal(key: keyof Prefs) {
    return this._refusalByKey[key];
  }

  updatePreferences(patch: Partial<Prefs>) {
    const prefs = this._state.get().prefs;
    for (const key of Object.keys(patch) as (keyof Prefs)[]) {
      if (!(key in this._savedValueByKey)) Object.assign(this._savedValueByKey, { [key]: prefs[key] });
      const debouncer = this._saveDebouncerFor(key);
      if (!debouncer.store.state.isPending) this._countPendingSave(key, 1); // one per save, not per call
      debouncer.maybeExecute();
    }
    this._showPreferences(patch);
  }

  private _saveDebouncerFor(key: keyof Prefs) {
    this._saveDebouncersByKey[key] ??= this._register(
      disposablePacer(new Debouncer<() => void>(() => void this._save(key), { wait: SAVE_PAUSE_MS })),
    );
    return this._saveDebouncersByKey[key];
  }

  applySharedPreferences(shared: Prefs) {
    const current = this._state.get().prefs;
    const prefs = { ...shared };
    for (const key of Object.keys(prefs) as (keyof Prefs)[])
      if (this._pendingSavesByKey.has(key)) Object.assign(prefs, { [key]: current[key] });
      else if (key in this._savedValueByKey) Object.assign(this._savedValueByKey, { [key]: shared[key] });
    if (JSON.stringify(prefs) === JSON.stringify(current)) return;
    const isHiddenChanged = hiddenChangeKindsOf(prefs).join() !== hiddenChangeKindsOf(current).join();
    this._state.set({ prefs });
    void this._queryClient.invalidateQueries({ queryKey: ["config"] });
    if (isHiddenChanged) this._onDidChangeHiddenChanges.fire();
  }

  /** Sends the preference as it stands now; a refusal puts back only what was refused. */
  private async _save(key: keyof Prefs) {
    const sent = this._state.get().prefs[key];
    try {
      await this._savePreferences({ [key]: sent });
      Object.assign(this._savedValueByKey, { [key]: sent });
      this._markRefused(key);
      void this._queryClient.invalidateQueries({ queryKey: ["config"] }); // Settings reads the file again
    } catch (error) {
      const reason = error instanceof Error ? error.message : "nit didn't take this value.";
      // A newer edit of the same preference is on its own way: leave it.
      if (this._state.get().prefs[key] === sent) this._showPreferences({ [key]: this._savedValueByKey[key] });
      this._markRefused(key, { reason, sent });
      if (!this._state.get().settingsOpen) this._notifications.error(`Couldn't save that setting: ${reason}`);
    } finally {
      this._countPendingSave(key, -1);
    }
  }

  /** The value on the page, and the review read again when it changes what the diff leaves out. */
  private _showPreferences(patch: Partial<Prefs>) {
    const before = hiddenChangeKindsOf(this._state.get().prefs).join();
    this._state.set((s) => ({ prefs: { ...s.prefs, ...patch } }));
    if (hiddenChangeKindsOf(this._state.get().prefs).join() !== before) this._onDidChangeHiddenChanges.fire();
  }

  private _markRefused(key: keyof Prefs, refusal?: Refusal) {
    if (refusal) this._refusalByKey[key] = refusal;
    else delete this._refusalByKey[key];
    this._onDidChangeRefusal.fire();
  }

  private _countPendingSave(key: keyof Prefs, by: number) {
    const count = (this._pendingSavesByKey.get(key) ?? 0) + by;
    if (count > 0) this._pendingSavesByKey.set(key, count);
    else this._pendingSavesByKey.delete(key);
  }
}

/** Why this preference's last save was refused, if it was: Settings says it by the setting's row. */
export function usePreferenceRefusal(key: keyof Prefs | undefined) {
  const preferences = useService(IPreferencesService);
  return useEvent(preferences.onDidChangeRefusal, () => (key ? preferences.getRefusal(key) : undefined));
}
