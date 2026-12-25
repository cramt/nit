/**
 * Lifetimes. Anything that must stop (a listener, a timer, a subscription, a pacer) is a
 * disposable, and is registered with the object that owns it, so it ends when its owner does.
 */
export interface IDisposable {
  dispose(): void;
}

export const toDisposable = (dispose: () => void): IDisposable => ({ dispose });

/** Everything one owner must stop. Disposing it disposes each, once, newest first. */
export class DisposableStore implements IDisposable {
  private readonly _items = new Set<IDisposable>();
  private _isDisposed = false;

  get isDisposed() {
    return this._isDisposed;
  }

  /** Registers `item` and returns it. Added after disposal, it is disposed at once. */
  add<T extends IDisposable>(item: T): T {
    if (this._isDisposed) {
      if (import.meta.env?.DEV) console.warn("A disposable was added to a store that is already disposed.");
      item.dispose();
    } else this._items.add(item);
    return item;
  }

  /** Disposes what it holds and stays usable. */
  clear() {
    const items = [...this._items].reverse();
    this._items.clear();
    for (const item of items) item.dispose();
  }

  dispose() {
    if (this._isDisposed) return;
    this._isDisposed = true;
    this.clear();
  }
}

/** At most one of a thing at a time: setting the next disposes the last. */
export class MutableDisposable<T extends IDisposable> implements IDisposable {
  private _value: T | undefined;
  private _isDisposed = false;

  get value(): T | undefined {
    return this._value;
  }

  set value(next: T | undefined) {
    if (next === this._value) return;
    this._value?.dispose();
    this._value = undefined;
    if (this._isDisposed) next?.dispose();
    else this._value = next;
  }

  clear() {
    this.value = undefined;
  }

  dispose() {
    this._isDisposed = true;
    this._value?.dispose();
    this._value = undefined;
  }
}

/** A base for anything with a lifetime: `_register` what must end with it. */
export abstract class Disposable implements IDisposable {
  protected readonly _store = new DisposableStore();

  protected _register<T extends IDisposable>(item: T): T {
    return this._store.add(item);
  }

  dispose() {
    this._store.dispose();
  }
}
