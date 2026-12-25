import { disposableTimeout } from "../base/async";
import type { api } from "./api";
import { createServiceId } from "./instantiation";
import type { State } from "./state";
import type { IStore } from "./store";

/** The store's field this service owns (`license`), and the Settings fields it opens. */
export type LicenseSlice = Pick<State, "license" | "settingsOpen" | "settingsSection">;

/** Whether AI features are locked in this state: Community. Unknown counts as unlocked. */
export const isAiLockedIn = (s: Pick<State, "license">) => s.license?.edition.edition === "community";

/** Which edition this nit is: Community or Pro. The server decides; the page only saves a trip to be told. */
export interface ILicenseService {
  /**
   * Asks the server which edition this nit is: as the page loads, and after a key changes.
   * `check` also has nit ask Dodo about the key now (Settings' Check again), and throws when it
   * couldn't (nit unreachable, or the keychain prompt unanswered), for the press to say so;
   * without it a failure is quiet and the page asks again later.
   */
  loadLicense(check?: boolean): Promise<void>;
  /** Whether AI features are locked: Community. Unknown counts as unlocked. */
  readonly isAiLocked: boolean;
  /** Opens Settings at nit Pro. */
  openProSettings(): void;
}

export const ILicenseService = createServiceId<ILicenseService>("licenseService");

const KEYCHAIN_WAITING =
  "Your system is asking whether nit may read its keychain. Answer it to turn on nit Pro and your saved keys.";

/** Why Check again read nothing, short enough for its row. */
const KEYCHAIN_HOLDS_CHECK = "Answer your system's keychain prompt first.";

export class LicenseService implements ILicenseService {
  private _saidWaiting = false;

  constructor(
    private readonly _state: IStore<LicenseSlice>,
    private readonly _readLicense: (typeof api)["license"],
    /** Says why the edition isn't known yet. */
    private readonly _say: (message: string) => void = () => {},
  ) {}

  async loadLicense(check = false) {
    try {
      const license = await this._readLicense(check);
      if (license.keychainWaiting) {
        // Not known yet, which counts as unlocked: the answer is kept out, said once, and asked for again.
        if (!this._saidWaiting) this._say(KEYCHAIN_WAITING);
        this._saidWaiting = true;
        disposableTimeout(() => void this.loadLicense(), 2000);
        // Check again read nothing: its row says what holds it up, not that it checked.
        if (check) throw new Error(KEYCHAIN_HOLDS_CHECK);
        return;
      }
      this._state.set({ license });
    } catch (e) {
      if (check) throw e;
    }
  }

  get isAiLocked() {
    return isAiLockedIn(this._state.get());
  }

  openProSettings() {
    this._state.set({ settingsOpen: true, settingsSection: "license" });
  }
}
