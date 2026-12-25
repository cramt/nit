import { AsyncRetryer } from "@tanstack/pacer/async-retryer";
import { Debouncer } from "@tanstack/pacer/debouncer";
import type { IDisposable } from "../base/lifecycle";
import type { api } from "./api";
import type { DraftsInFlight } from "./reviewService";
import type { State } from "./state";
import type { IStore } from "./store";
import type { Draft } from "./types";

/** Where drafts are kept until the server has them (browser storage), so a test can give its own. */
export type DraftBackups = Pick<Storage, "getItem" | "setItem" | "removeItem"> & { keys(): string[] };

export const browserDraftBackups = (): DraftBackups => ({
  getItem: (key) => localStorage.getItem(key),
  setItem: (key, value) => localStorage.setItem(key, value),
  removeItem: (key) => localStorage.removeItem(key),
  keys: () => Object.keys(localStorage),
});

/** The store's fields the saver writes (saving marks) and reads (the drafts as they stand, the repo). */
export type DraftSaverSlice = Pick<State, "drafts" | "saving" | "data">;

const SAVE_PAUSE_MS = 300;
/** A save that failed is tried again this often, until it goes through. */
const RETRY_WAIT_MS = 3000;

type DraftSaves = { pauseDebouncer: Debouncer<(d: Draft) => void>; retryer: AsyncRetryer<(d: Draft) => Promise<void>> };

/**
 * Saving drafts: each 300ms after its last edit, kept in browser storage until the server has it,
 * and tried again every 3s while saving fails. Owned by the drafts service, which composes them.
 */
export class DraftSaver implements IDisposable {
  private readonly _savesById = new Map<string, DraftSaves>();
  /** The save of each draft the server hasn't answered yet. */
  private readonly _sendingById = new Map<string, Promise<unknown>>();

  constructor(
    private readonly _state: IStore<DraftSaverSlice>,
    private readonly _saveDraft: (typeof api)["saveDraft"],
    private readonly _inFlight: { unsaved: Set<string>; deleted: Set<string> } & DraftsInFlight,
    private readonly _backups: DraftBackups,
  ) {}

  /** The backups left for this review, newest edit or not: the drafts service decides what to keep. */
  readBackups(): { key: string; draft: Draft | null }[] {
    let keys: string[] = [];
    try {
      keys = this._backups.keys().filter((key) => key.startsWith(this._backupPrefix()));
    } catch {}
    return keys.map((key) => {
      try {
        return { key, draft: JSON.parse(this._backups.getItem(key) as string) as Draft };
      } catch {
        return { key, draft: null };
      }
    });
  }

  removeBackupKey(key: string) {
    try {
      this._backups.removeItem(key);
    } catch {}
  }

  dispose() {
    for (const id of [...this._savesById.keys()]) this.stopSaving(id);
  }

  // Every review shares the one server's origin, so a backup names its repository too.
  private _backupPrefix() {
    const data = this._state.get().data;
    return `nit.draft.${data?.repo ?? ""}:${data?.branch ?? ""}.`;
  }

  removeBackup(id: string) {
    try {
      this._backups.removeItem(this._backupPrefix() + id);
    } catch {}
  }

  /** Whether this is still the draft as it stands: an edit made during a save is on its own way. */
  private _isLatest(draft: Draft) {
    return this._state.get().drafts.find((d) => d.id === draft.id)?.updatedAt === draft.updatedAt;
  }

  /** Once the save of this draft already sent has its answer, whichever it is. */
  async whenSent(id: string) {
    await this._sendingById.get(id)?.catch(() => {});
  }

  private async _save(draft: Draft) {
    this._state.set((s) => ({ saving: { ...s.saving, [draft.id]: "saving" } }));
    const sending = this._saveDraft(draft);
    this._sendingById.set(draft.id, sending);
    try {
      await sending;
      // The newer edit has its own, newer backup: that one stays.
      if (this._isLatest(draft)) {
        this._inFlight.unsaved.delete(draft.id);
        this.removeBackup(draft.id);
      }
      this._state.set((s) => {
        const { [draft.id]: _, ...saving } = s.saving;
        return { saving };
      });
    } catch (error) {
      if (this._isLatest(draft)) this._state.set((s) => ({ saving: { ...s.saving, [draft.id]: "error" } }));
      throw error; // to the retryer
    } finally {
      if (this._sendingById.get(draft.id) === sending) this._sendingById.delete(draft.id);
    }
  }

  /**
   * A draft is saved 300ms after its last edit; a save that fails is tried again every 3s until it
   * goes through (the text is in browser storage meanwhile). A newer edit replaces those tries.
   */
  persist(draft: Draft, isNow = false) {
    this._inFlight.unsaved.add(draft.id);
    try {
      this._backups.setItem(this._backupPrefix() + draft.id, JSON.stringify(draft));
    } catch {}
    let saves = this._savesById.get(draft.id);
    if (!saves) {
      // A new save of the draft replaces the last one's tries (AsyncRetryer aborts them itself).
      const retryer = new AsyncRetryer((d: Draft) => this._save(d), {
        maxAttempts: Number.POSITIVE_INFINITY,
        backoff: "fixed",
        baseWait: RETRY_WAIT_MS,
        throwOnError: false,
      });
      const pauseDebouncer = new Debouncer<(d: Draft) => void>((d) => void retryer.execute(d), { wait: SAVE_PAUSE_MS });
      saves = { pauseDebouncer, retryer };
      this._savesById.set(draft.id, saves);
    }
    saves.retryer.abort(); // the last version's retries stop now; a save already sent still lands
    saves.pauseDebouncer.maybeExecute(draft);
    if (isNow) saves.pauseDebouncer.flush();
  }

  /**
   * Saves the draft now, in place of the save that was waiting. Rejects when the server doesn't
   * take it; the tries every 3s go on then, as after any failed save.
   */
  async saveNow(draft: Draft) {
    this.stopSaving(draft.id);
    try {
      await this._save(draft);
    } catch (error) {
      this.persist(draft);
      throw error;
    }
  }

  /** No more saves of this draft: the one waiting is dropped, and so are its retries. */
  stopSaving(id: string) {
    const saves = this._savesById.get(id);
    saves?.pauseDebouncer.cancel();
    saves?.retryer.abort();
    this._savesById.delete(id);
  }
}
