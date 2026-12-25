import { Debouncer } from "@tanstack/pacer/debouncer";
import { disposablePacer } from "./async";
import { type IDisposable, toDisposable } from "./lifecycle";

/**
 * Events. An `Event<T>` is a function that takes a listener and returns the disposable that
 * removes it; an `Emitter<T>` is what fires one. An owner keeps the emitter private and exposes
 * `emitter.event` as `onDid…`.
 */
export type Event<T> = (listener: (value: T) => void) => IDisposable;

export class Emitter<T> implements IDisposable {
  private readonly _listeners = new Set<(value: T) => void>();

  /** Subscribe; the result unsubscribes. */
  readonly event: Event<T> = (listener) => {
    this._listeners.add(listener);
    return toDisposable(() => this._listeners.delete(listener));
  };

  get hasListeners() {
    return this._listeners.size > 0;
  }

  /** Tells every listener there is now, in the order they subscribed. */
  fire(value: T) {
    for (const listener of [...this._listeners]) if (this._listeners.has(listener)) listener(value);
  }

  dispose() {
    this._listeners.clear();
  }
}

// A namespace beside the type, so it reads `Event.map(…)`.
export namespace Event {
  /** Fires for the first value only. */
  export const once =
    <T>(event: Event<T>): Event<T> =>
    (listener) => {
      const subscription = event((value) => {
        subscription.dispose();
        listener(value);
      });
      return subscription;
    };

  export const map =
    <T, U>(event: Event<T>, to: (value: T) => U): Event<U> =>
    (listener) =>
      event((value) => listener(to(value)));

  export const filter =
    <T>(event: Event<T>, keep: (value: T) => boolean): Event<T> =>
    (listener) =>
      event((value) => {
        if (keep(value)) listener(value);
      });

  /** Fires when any of them does. */
  export const any =
    <T>(...events: Event<T>[]): Event<T> =>
    (listener) => {
      const subscriptions = events.map((event) => event(listener));
      return toDisposable(() => {
        for (const subscription of subscriptions) subscription.dispose();
      });
    };

  /** Fires with the last value once `waitMs` pass without another. */
  export const debounced =
    <T>(event: Event<T>, waitMs: number): Event<T> =>
    (listener) => {
      const debouncer = disposablePacer(new Debouncer(listener, { wait: waitMs }));
      const subscription = event((value) => debouncer.maybeExecute(value));
      return toDisposable(() => {
        subscription.dispose();
        debouncer.dispose();
      });
    };
}

/**
 * Listens on a DOM target until disposed: the one way a listener is attached outside React
 * props, so it has an owner and can be removed.
 */
export function onDom<K extends keyof WindowEventMap>(
  target: Window,
  type: K,
  handler: (event: WindowEventMap[K]) => void,
  options?: AddEventListenerOptions | boolean,
): IDisposable;
export function onDom<K extends keyof DocumentEventMap>(
  target: Document,
  type: K,
  handler: (event: DocumentEventMap[K]) => void,
  options?: AddEventListenerOptions | boolean,
): IDisposable;
export function onDom<K extends keyof HTMLElementEventMap>(
  target: HTMLElement,
  type: K,
  handler: (event: HTMLElementEventMap[K]) => void,
  options?: AddEventListenerOptions | boolean,
): IDisposable;
export function onDom(
  target: EventTarget,
  type: string,
  handler: (event: globalThis.Event) => void,
  options?: AddEventListenerOptions | boolean,
): IDisposable;
export function onDom(
  target: EventTarget,
  type: string,
  handler: (event: never) => void,
  options?: AddEventListenerOptions | boolean,
): IDisposable {
  target.addEventListener(type, handler as EventListener, options);
  return toDisposable(() => target.removeEventListener(type, handler as EventListener, options));
}
