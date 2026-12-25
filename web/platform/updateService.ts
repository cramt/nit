import { createServiceId } from "./instantiation";
import type { INotificationService, ToastLook } from "./notificationService";
import type { AgentEvent } from "./types";

export type UpdateFound = Extract<AgentEvent, { type: "update" }>;
export type UpdateProgress = Extract<AgentEvent, { type: "update-progress" }>;
export type AvailableUpdate = { current: string; latest: string; install: UpdateFound["install"]; auto: boolean };
/** The release notes asked for: after `from` up to `to` (this nit when null). */
export type WhatsNew = { from: string | null; to: string | null; upcoming: boolean };

/**
 * Whether nit installs this update itself, once no AI job is running: the setting is on and this
 * nit is a release of its own. Homebrew's copy and a build from source are never updated for you.
 */
export const installsItself = (update: AvailableUpdate) => update.auto && update.install === "binary";

/** What the server says of nit's own update when a page asks (`/api/about`). */
export type UpdateStatus = {
  version: string;
  build: string;
  latest: string | null;
  install: UpdateFound["install"];
  auto: boolean;
  /** The version whose notes were last shown, when this nit's haven't been since it updated. */
  notesFrom?: string | null;
  update:
    | { state: "running"; stage: UpdateProgress["stage"]; done: number; total: number; since: number }
    | { state: "failed"; reason: string }
    | { state: "updated"; to: string }
    | null;
};

/** The step an update is on, in a few words. */
export function stepLabel(step: Pick<UpdateProgress, "stage" | "done" | "total">, latest: string) {
  if (step.stage === "download")
    return step.total
      ? `Downloading ${toMegabytes(step.done)} of ${toMegabytes(step.total)} MB`
      : `Downloading ${toMegabytes(step.done)} MB`;
  if (step.stage === "brew") return "Upgrading with Homebrew…";
  if (step.stage === "restart") return "Restarting…";
  // A page that loaded mid-update may not know the version yet.
  const nit = latest ? `nit ${latest}` : "nit";
  if (step.stage === "brew-download") return `Homebrew is downloading ${nit}…`;
  return step.stage === "install" ? `Installing ${nit}…` : `Updating to ${nit}…`;
}

/**
 * A newer nit: said by the badge in the page's bar (`UpdateBadge.tsx`) and in the palette, installed
 * when asked, and the page reloaded after. Whether an update is under way is the server's to say,
 * not the page's: every page reads it as it loads and hears each step, so a reload or another tab
 * shows the same thing.
 */
export interface IUpdateService {
  /** What the server holds, read as a page loads: the offer, an update under way, or one just done. */
  applyStatus(status: UpdateStatus): void;
  /** Asks the server for that, on a page whose own requests don't. */
  loadStatus(): Promise<void>;
  /** The nit serving the page said hello: after a restart onto another build, the page reloads once. */
  handleHello(build: string): void;
  /** A newer nit was found. */
  handleUpdateFound(update: UpdateFound): void;
  /** How an update asked for from the page is going. */
  handleProgress(progress: UpdateProgress): void;
  /** The update didn't happen; the running nit is as it was. */
  handleFailure(reason: string): void;
  /** Asks nit to update itself, and opens the badge on it; how it goes arrives on the live connection. */
  startUpdate(): Promise<void>;
  /** Shows what changed after `from` up to `to` (this nit when null); `upcoming` for a newer nit. */
  showNotes(from: string | null, to: string | null, upcoming?: boolean): void;
}

export const IUpdateService = createServiceId<IUpdateService>("updateService");

/** Where the newer nit is kept on the page (the store's `update`, which the palette reads). */
export type Updating = Pick<UpdateProgress, "stage" | "done" | "total" | "since">;
export type UpdateStore = {
  get(): { update: AvailableUpdate | null; updating: Updating | null; settingsOpen: boolean };
  set(
    patch: Partial<{
      update: AvailableUpdate;
      updating: Updating | null;
      updateFailed: string | null;
      updateOpen: boolean;
      whatsNew: WhatsNew;
    }>,
  ): void;
};

/** What the service needs from the browser, so a test can give its own. */
export type UpdateEnvironment = {
  /** When the page last reloaded itself for a new build, if this tab remembers. */
  readLastReloadMs(): number;
  writeLastReloadMs(ms: number): void;
  nowMs(): number;
  reload(): void;
  postUpdate(): Promise<{ ok: boolean; error?: string }>;
  /** The version this tab was last told it updated to. */
  readTold(): string | null;
  writeTold(version: string): void;
  getStatus(): Promise<UpdateStatus | null>;
  /** Tells the server this nit's notes were shown, so no other page shows them again. */
  postNotesSeen(): Promise<void>;
};

const RELOADED_KEY = "nit-reloaded";
const TOLD_KEY = "nit.update.told";
/** A build that changes again this soon after a reload is left alone: reloading again would loop. */
const RELOAD_GUARD_MS = 10_000;

/** A status read this soon after the server took the update may have been asked for before it did. */
const LATE_STATUS_MS = 1000;

const tryOr = <T>(read: () => T, fallback: T): T => {
  try {
    return read();
  } catch {
    return fallback;
  }
};

export const browserUpdateEnvironment: UpdateEnvironment = {
  readLastReloadMs: () => tryOr(() => Number(sessionStorage.getItem(RELOADED_KEY) ?? 0), 0),
  writeLastReloadMs: (ms) => tryOr(() => sessionStorage.setItem(RELOADED_KEY, String(ms)), undefined),
  nowMs: () => Date.now(),
  reload: () => location.reload(),
  readTold: () => tryOr(() => sessionStorage.getItem(TOLD_KEY), null),
  writeTold: (version) => tryOr(() => sessionStorage.setItem(TOLD_KEY, version), undefined),
  // Not kept only means another page says so too.
  postNotesSeen: () =>
    fetch("/api/changes/seen", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" }).then(
      () => undefined,
      () => undefined,
    ),
  getStatus: () =>
    fetch("/api/about")
      .then((r) => (r.ok ? (r.json() as Promise<UpdateStatus>) : null))
      .catch(() => null),
  // The server's own route: every review shares one nit.
  postUpdate: async () => {
    const res = await fetch("/api/update", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: "{}",
    }).catch(() => null);
    if (res?.ok) return { ok: true };
    const data = (await res?.json().catch(() => ({}))) as { error?: string } | undefined;
    return { ok: false, error: data?.error };
  },
};

const toMegabytes = (bytes: number) => Math.max(1, Math.round(bytes / 1024 / 1024));

export class UpdateService implements IUpdateService {
  /** The build of the nit that served this page first: another one after a reconnect means reload. */
  private _firstBuild: string | null = null;
  /**
   * Until when a status that says no update is running isn't believed: from the press until the
   * server has taken it. It may ask GitHub first, and a status read meanwhile (or the last
   * failure, on Try again) would put the offer back, as if nothing had been pressed.
   */
  private _unsettledUntilMs = 0;

  constructor(
    private readonly _notifications: INotificationService,
    private readonly _store: UpdateStore,
    private readonly _environment: UpdateEnvironment = browserUpdateEnvironment,
  ) {}

  handleHello(build: string) {
    this._reloadOnto(build);
  }

  /** Loads the page again when another build answers than the one that served it; true when it does. */
  private _reloadOnto(build: string) {
    if (this._firstBuild === null) {
      this._firstBuild = build;
      return false;
    }
    if (build === this._firstBuild) return false;
    const now = this._environment.nowMs();
    if (now - this._environment.readLastReloadMs() < RELOAD_GUARD_MS) return false;
    this._environment.writeLastReloadMs(now);
    this._environment.reload();
    return true;
  }

  handleUpdateFound({ current, latest, install, auto }: UpdateFound) {
    this._store.set({ update: { current, latest, install, auto } });
  }

  applyStatus(status: UpdateStatus) {
    // The page that loads next reads the status for itself.
    if (this._reloadOnto(status.build)) return;
    const { latest, install, auto } = status;
    const running = status.update?.state === "running" ? status.update : null;
    // An update this page shows that the server no longer runs is over: its step goes.
    const over = !running && this._isUpdating && this._environment.nowMs() >= this._unsettledUntilMs;
    if (running) this.handleProgress({ type: "update-progress", ...running });
    else if (over) this._store.set({ updating: null });
    if (latest) this.handleUpdateFound({ type: "update", current: status.version, latest, install, auto });
    // A page with no live connection hears why here.
    if (over && status.update?.state === "failed") this.handleFailure(status.update.reason);
    // However it was updated (here, Homebrew, install.sh), nit says what changed once: the server
    // keeps whose notes were shown, this tab that it said so.
    const { notesFrom, version } = status;
    if (notesFrom && this._environment.readTold() !== version) {
      this._environment.writeTold(version);
      void this._environment.postNotesSeen();
      this._notifications.toastManager.add({
        title: `Updated to nit ${version}`,
        data: { notes: () => this.showNotes(notesFrom, version) } satisfies ToastLook,
      });
    }
  }

  async loadStatus() {
    const status = await this._environment.getStatus();
    if (status) this.applyStatus(status);
  }

  handleProgress({ stage, done, total, since }: UpdateProgress) {
    this._store.set({ updating: { stage, done, total, since }, updateFailed: null });
  }

  private get _isUpdating() {
    return this._store.get().updating !== null;
  }

  handleFailure(reason: string) {
    this._store.set({ updating: null, updateFailed: reason });
  }

  async startUpdate() {
    // Settings → About says how it goes in its own row, and covers the badge.
    if (!this._store.get().settingsOpen) this._store.set({ updateOpen: true });
    // Settings → About can show a newer nit before the server's offer reaches this page: ask the
    // server what it found, rather than do nothing.
    const update = this._store.get().update ?? (await this._foundByServer());
    if (!update) return this.handleFailure("nit didn't find the newer release. Try again in a minute.");
    // Built from source: nit can't update it, and the badge says how to.
    if (update.install === "source") return;
    this._unsettledUntilMs = Number.POSITIVE_INFINITY;
    // Shown at once; the server's own `start` step follows and says when it began.
    this.handleProgress({
      type: "update-progress",
      stage: "start",
      done: 0,
      total: 0,
      since: this._environment.nowMs(),
    });
    const answer = await this._environment.postUpdate();
    this._unsettledUntilMs = this._environment.nowMs() + LATE_STATUS_MS;
    if (!answer.ok) this.handleFailure(answer.error ?? "nit couldn't start the update.");
  }

  /** The newer nit the server knows of, kept as this page's offer; null when it knows of none. */
  private async _foundByServer(): Promise<AvailableUpdate | null> {
    const status = await this._environment.getStatus();
    if (!status?.latest) return null;
    const update = { current: status.version, latest: status.latest, install: status.install, auto: status.auto };
    this._store.set({ update });
    return update;
  }

  showNotes(from: string | null, to: string | null, upcoming = false) {
    this._store.set({ whatsNew: { from, to, upcoming } });
  }
}
