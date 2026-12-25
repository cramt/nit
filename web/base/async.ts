import { type IDisposable, toDisposable } from "./lifecycle";

/**
 * Time. The one file in `web/` that calls a timer function (`scripts/layers.ts` checks it):
 * everything here returns a disposable, so a delayed call ends with whatever asked for it.
 * Waiting for input to settle, throttling, queues, batches and retries are TanStack Pacer's;
 * `disposablePacer` puts one under an owner.
 */

/** Calls `run` once, `delayMs` from now, unless disposed first. */
export function disposableTimeout(run: () => void, delayMs = 0): IDisposable {
  const handle = setTimeout(run, delayMs);
  return toDisposable(() => clearTimeout(handle));
}

/** Calls `run` every `intervalMs` until disposed. */
export function disposableInterval(run: () => void, intervalMs: number): IDisposable {
  const handle = setInterval(run, intervalMs);
  return toDisposable(() => clearInterval(handle));
}

/** Calls `run` before the next paint, unless disposed first. */
export function scheduleAtNextFrame(run: () => void): IDisposable {
  const handle = requestAnimationFrame(run);
  return toDisposable(() => cancelAnimationFrame(handle));
}

/**
 * Calls `attempt` now and then once a frame until it returns true, at most `maxFrames` more times
 * (focusing an element Pierre mounts a frame or two late, say). Disposing it stops the tries.
 */
export function retryEachFrame(attempt: () => boolean, maxFrames: number): IDisposable {
  let handle: ReturnType<typeof requestAnimationFrame> | undefined;
  let framesLeft = maxFrames;
  const tryOnce = () => {
    handle = undefined;
    if (!attempt() && framesLeft-- > 0) handle = requestAnimationFrame(tryOnce);
  };
  tryOnce();
  return toDisposable(() => {
    if (handle !== undefined) cancelAnimationFrame(handle);
  });
}

/** Calls `run` on every frame until disposed: for following something whose place only layout knows. */
export function eachFrame(run: () => void): IDisposable {
  let handle = requestAnimationFrame(function tick() {
    run();
    handle = requestAnimationFrame(tick);
  });
  return toDisposable(() => cancelAnimationFrame(handle));
}

/**
 * Resolves once the page has painted what was just drawn (two frames on), so a message put up
 * before heavy work is seen. A hidden tab paints nothing and gets no frames, so it also resolves
 * after `maxWaitMs`: the work must not wait for a tab to be looked at.
 */
export function whenPainted(maxWaitMs = 100): Promise<void> {
  return new Promise((resolve) => {
    const giveUp = disposableTimeout(done, maxWaitMs);
    const frames =
      typeof requestAnimationFrame === "function"
        ? scheduleAtNextFrame(() => scheduleAtNextFrame(done))
        : toDisposable(() => {});
    function done() {
      giveUp.dispose();
      frames.dispose();
      resolve();
    }
  });
}

/** Calls `run` when the page has nothing more pressing (soon, where the browser can't say). */
export function runWhenIdle(run: () => void): IDisposable {
  if (typeof requestIdleCallback !== "function") return disposableTimeout(run);
  const handle = requestIdleCallback(run);
  return toDisposable(() => cancelIdleCallback(handle));
}

/**
 * One delayed call that can be asked for again: `schedule()` starts the wait over, so however
 * often it is asked, `run` happens once, `delayMs` after the last ask.
 */
export class RunOnceScheduler implements IDisposable {
  private _handle: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly _run: () => void,
    private readonly _delayMs: number,
  ) {}

  get isScheduled() {
    return this._handle !== undefined;
  }

  schedule(delayMs = this._delayMs) {
    this.cancel();
    this._handle = setTimeout(() => {
      this._handle = undefined;
      this._run();
    }, delayMs);
  }

  cancel() {
    clearTimeout(this._handle);
    this._handle = undefined;
  }

  dispose() {
    this.cancel();
  }
}

/** A request that can be given up: cancelling aborts its signal, and so does disposing. */
export class CancellationTokenSource implements IDisposable {
  private readonly _controller = new AbortController();

  get signal(): AbortSignal {
    return this._controller.signal;
  }

  get isCancelled() {
    return this._controller.signal.aborted;
  }

  cancel() {
    this._controller.abort();
  }

  dispose() {
    this.cancel();
  }
}

/** A Pacer instance (debouncer, throttler, queuer…) that is cancelled with its owner. */
export function disposablePacer<T extends { cancel(): void }>(pacer: T): T & IDisposable {
  return Object.assign(pacer, { dispose: () => pacer.cancel() });
}
