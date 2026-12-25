import { disposableTimeout } from "../base/async";
import { Emitter, type Event } from "../base/event";
import { Disposable, MutableDisposable } from "../base/lifecycle";
import { appScheme } from "./hostLinks";
import { createServiceId } from "./instantiation";

/**
 * Whether nit's server is there. Something the page asked went unanswered (`lost`): the server is
 * asked again each second, and once it has been gone for a few, `unreachable` is set, which the
 * top bar shows with how to start nit (`ConnectionBar.tsx`), until it is back.
 */
export interface IConnectionService {
  /** A request, or the live connection, found no server. */
  lost(): void;
  /** The server answers again, after the page said it was gone. */
  readonly onDidReturn: Event<void>;
  /** Starts nit where its app is (the Mac app's address); false where there is none to start. */
  readonly canStart: boolean;
  start(): void;
  /**
   * After `start`: `starting` until nit answers, `stuck` once it hasn't for a while (it is then
   * started by hand); `no` before, and once nit is back.
   */
  readonly starting: Starting;
  readonly onDidChangeStarting: Event<void>;
}

export type Starting = "no" | "starting" | "stuck";

export const IConnectionService = createServiceId<IConnectionService>("connectionService");

/** What the service needs from the browser, so a test can give its own. */
export type ConnectionEnvironment = {
  /** Whether the server answers. */
  ask(): Promise<boolean>;
  /** The address nit's Mac app opens at, which starts nit; null where there is no app. */
  readonly app: string | null;
  open(url: string): void;
  readonly askEveryMs: number;
  /** How long a start may take before the page says to start nit by hand. */
  readonly startWaitMs: number;
};

export const browserConnectionEnvironment = (): ConnectionEnvironment => {
  const scheme = appScheme();
  return {
    ask: () =>
      fetch("/api/about", { signal: AbortSignal.timeout(5000) }).then(
        () => true,
        () => false,
      ),
    app: scheme ? `${scheme}://start` : null,
    open: (url) => location.assign(url),
    askEveryMs: 1000,
    startWaitMs: 10_000,
  };
};

/** How many asks in a row go unanswered before the page says so: a restart is over by then. */
const MISSES = 3;

export class ConnectionService extends Disposable implements IConnectionService {
  private readonly _didReturn = this._register(new Emitter<void>());
  readonly onDidReturn = this._didReturn.event;
  private readonly _next = this._register(new MutableDisposable());
  private readonly _startWait = this._register(new MutableDisposable());
  private readonly _didChangeStarting = this._register(new Emitter<void>());
  readonly onDidChangeStarting = this._didChangeStarting.event;
  private _starting: Starting = "no";
  private _isAsking = false;
  private _hasSaid = false;

  constructor(
    private readonly _state: { get(): { updating: unknown }; set(patch: { unreachable: boolean }): void },
    private readonly _environment: ConnectionEnvironment,
  ) {
    super();
  }

  get canStart() {
    return this._environment.app !== null;
  }

  get starting() {
    return this._starting;
  }

  private _setStarting(starting: Starting) {
    if (this._starting === starting) return;
    this._starting = starting;
    this._didChangeStarting.fire();
  }

  start() {
    if (!this._environment.app) return;
    this._setStarting("starting");
    this._environment.open(this._environment.app);
    this._startWait.value = disposableTimeout(() => this._setStarting("stuck"), this._environment.startWaitMs);
  }

  lost() {
    if (this._isAsking) return;
    this._isAsking = true;
    this._askAgain(0);
  }

  private _askAgain(misses: number) {
    this._next.value = disposableTimeout(() => void this._ask(misses), this._environment.askEveryMs);
  }

  private async _ask(misses: number) {
    if (await this._environment.ask()) return this._back();
    // nit's own update restarts the server, and says so itself.
    if (!this._hasSaid && misses + 1 >= MISSES && !this._state.get().updating) this._say();
    this._askAgain(misses + 1);
  }

  private _say() {
    this._hasSaid = true;
    this._state.set({ unreachable: true });
  }

  private _back() {
    this._isAsking = false;
    this._startWait.clear();
    this._setStarting("no");
    if (!this._hasSaid) return;
    this._hasSaid = false;
    this._state.set({ unreachable: false });
    this._didReturn.fire();
  }
}
