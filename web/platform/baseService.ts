import { Emitter, type Event } from "../base/event";
import type { api } from "./api";
import type { IDraftsService } from "./draftsService";
import { createServiceId } from "./instantiation";
import type { INotificationService } from "./notificationService";
import type { IReviewPostService } from "./reviewPostService";
import type { State } from "./state";
import type { IStore } from "./store";

/** What the review is compared with. */
export interface IBaseService {
  /**
   * Opens the review compared with `base` (a branch or a commit) in place of this one. What you
   * were writing is saved first and goes with it; one that can't be saved keeps you here.
   */
  changeBase(base: string): Promise<void>;
  /**
   * The base being changed to, from the pick until the other review opens (the page leaves);
   * null when none is, or once one couldn't be. A second pick meanwhile is ignored.
   */
  readonly changingTo: string | null;
  readonly onDidChangeChanging: Event<void>;
}

export const IBaseService = createServiceId<IBaseService>("baseService");

/** What the service asks of nit's server. */
export type BaseApi = Pick<typeof api, "changeBase">;

const message = (e: unknown) => (e instanceof Error && e.message ? e.message : "Couldn't change the base.");

export class BaseService implements IBaseService {
  private _changingTo: string | null = null;
  private readonly _didChangeChanging = new Emitter<void>();
  readonly onDidChangeChanging = this._didChangeChanging.event;

  constructor(
    private readonly _state: IStore<Pick<State, "suggesting" | "data">>,
    private readonly _api: BaseApi,
    private readonly _drafts: Pick<IDraftsService, "finishEditing" | "readyToPost">,
    private readonly _reviewPost: Pick<IReviewPostService, "moveSummary">,
    private readonly _notifications: INotificationService,
    /** Goes to the review `id`, leaving this page. */
    private readonly _open: (id: string) => void,
  ) {}

  get changingTo() {
    return this._changingTo;
  }

  private _setChanging(base: string | null) {
    this._changingTo = base;
    this._didChangeChanging.fire();
  }

  async changeBase(base: string) {
    const s = this._state.get();
    if (this._changingTo !== null || base === s.data?.base) return;
    if (s.suggesting) return this._notifications.info("Finish the suggestion first: ⌘↵ keeps it, Esc drops it.");
    this._setChanging(base);
    try {
      this._drafts.finishEditing();
      await this._drafts.readyToPost().catch(() => {
        throw new Error("nit couldn't save your comments, so the base stays. Is nit still running?");
      });
      const { id } = await this._api.changeBase(base);
      this._reviewPost.moveSummary(id);
      // Still changing until the page leaves: what was picked stays said meanwhile.
      this._open(id);
    } catch (e) {
      this._setChanging(null);
      this._notifications.error(message(e));
    }
  }
}
