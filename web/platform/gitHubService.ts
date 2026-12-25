import type { api } from "./api";
import { createServiceId } from "./instantiation";
import { afterSeeing, liveGitHub } from "./live";
import type { INotificationService } from "./notificationService";
import type { State } from "./state";
import type { IStore } from "./store";
import type { GitHubState } from "./types";

/** The store's fields this service owns: the pull request and its comments new to you. */
export type GitHubSlice = Pick<State, "github" | "freshComments">;

/** The pull request and its threads on GitHub. */
export interface IGitHubService {
  /** Loads the pull request and its threads without blocking anything else. */
  loadPullRequest(fresh?: boolean): Promise<void>;
  /** Asks GitHub again now, for Try again: false when nit couldn't ask at all, which its caller says. */
  checkPullRequest(): Promise<boolean>;
  /**
   * The pull request's new state, pushed while the page is open: comments nobody here has seen
   * yet (not yours) are marked new until you look at their thread.
   */
  applyLiveUpdate(github: GitHubState): void;
  /** A thread was looked at: its comments are no longer new. */
  markThreadSeen(id: string): void;
  /** Resolve or reopen a thread: the screen changes at once, and changes back if GitHub refuses. */
  setThreadResolved(id: string, isResolved: boolean): Promise<void>;
}

export const IGitHubService = createServiceId<IGitHubService>("gitHubService");

/** What the service asks of nit's server. */
export type GitHubApi = Pick<typeof api, "github" | "resolveThread">;

export class GitHubService implements IGitHubService {
  /**
   * Counts loads, live pushes and resolves: a load answered after any of those since it was asked
   * is older than the screen, and is dropped.
   */
  private _changeCount = 0;

  constructor(
    private readonly _state: IStore<GitHubSlice>,
    private readonly _api: GitHubApi,
    private readonly _notifications: INotificationService,
  ) {}

  async loadPullRequest(fresh = false) {
    await this._load(fresh);
  }

  checkPullRequest() {
    return this._load(true);
  }

  /** Whether the server answered: one that can't be reached leaves the screen as it was, and local review keeps working. */
  private async _load(fresh: boolean) {
    const loadNumber = ++this._changeCount;
    try {
      const github = await this._api.github(fresh);
      if (loadNumber === this._changeCount) this._state.set({ github });
      return true;
    } catch {
      return false;
    }
  }

  applyLiveUpdate(github: GitHubState) {
    this._changeCount++;
    this._state.set((s) => liveGitHub(s, github));
  }

  markThreadSeen(id: string) {
    const freshComments = afterSeeing(this._state.get(), id);
    if (freshComments) this._state.set({ freshComments });
  }

  async setThreadResolved(id: string, isResolved: boolean) {
    const showResolved = (to: boolean) =>
      this._state.set((s) =>
        s.github?.status === "ready"
          ? {
              github: { ...s.github, threads: s.github.threads.map((t) => (t.id === id ? { ...t, resolved: to } : t)) },
            }
          : {},
      );
    this._changeCount++;
    showResolved(isResolved);
    try {
      await this._api.resolveThread(id, isResolved);
    } catch (error) {
      showResolved(!isResolved);
      this._notifications.error(error instanceof Error ? error.message : "GitHub didn't accept that.");
    }
  }
}
