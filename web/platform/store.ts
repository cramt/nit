import { useSelector } from "@tanstack/react-store";
import { Store as TanStackStore } from "@tanstack/store";
import type { Event } from "../base/event";
import { toDisposable } from "../base/lifecycle";

export type StatePatch<T> = Partial<T> | ((state: T) => Partial<T>);

/**
 * One reactive object the page reads from. Each service owns a slice of it (its fields) and is
 * handed the store narrowed to that slice, so a component's `useStore(s => s.field)` keeps
 * working whichever service changes the field.
 */
export interface IStore<T> {
  get(): T;
  set(patch: StatePatch<T>): void;
  readonly onDidChange: Event<void>;
}

/** TanStack Store underneath, in the shape the services are handed: a patch merges into the state. */
export class Store<T extends object> implements IStore<T> {
  /** For React (`useSelector`) and anything else that reads TanStack stores. */
  readonly source: TanStackStore<T>;

  constructor(initialState: T) {
    this.source = new TanStackStore(initialState);
  }

  get() {
    return this.source.get();
  }

  set(patch: StatePatch<T>) {
    this.source.setState((state) => ({ ...state, ...(typeof patch === "function" ? patch(state) : patch) }));
  }

  readonly onDidChange: Event<void> = (listener) => {
    const subscription = this.source.subscribe(() => listener());
    return toDisposable(() => subscription.unsubscribe());
  };
}

/**
 * A component's read of the store: re-rendered only when what `select` returns changes. With
 * `compare` (TanStack's `shallow`, say), a selector may return a new object or list each time.
 */
export const useStoreSelector = <T extends object, U>(
  store: Store<T>,
  select: (state: T) => U,
  compare?: (a: U, b: U) => boolean,
) => useSelector(store.source, select, { compare });
