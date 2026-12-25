import type { ReactNode } from "react";
import { Emitter, type Event } from "../base/event";
import { Disposable, type IDisposable, toDisposable } from "../base/lifecycle";
import { createServiceId, type ServiceAccessor } from "./instantiation";
import { useEvent, useService } from "./useService";

/** Something you can do from the keyboard and the palette: every action has a key, every key is discoverable. */
export type Action = {
  id: string;
  label: string;
  /** `Merge conflicts`: the merge view's own, listed apart so they don't stand before a review's. */
  group: "Review" | "Navigate" | "View" | "Merge conflicts";
  /** Shown in the palette and tooltips; also what the keyboard matches. */
  keys: string[];
  icon: ReactNode;
  /** Runs it, handed the services (an action is data, so it can't ask for them itself). */
  run: (services: ServiceAccessor) => void;
  when?: (services: ServiceAccessor) => boolean;
  /** Keyboard-only helpers (moving the cursor) stay out of the palette. */
  hidden?: boolean;
  /**
   * What can't be taken back asks first: in the palette, the first Enter turns the row into this
   * question and the second runs it.
   */
  confirm?: string;
};

/**
 * Every action the page offers, in the order they were registered: the keyboard, the palette and
 * the shortcuts sheet read them here, whoever registered them.
 */
export interface IActionRegistry {
  readonly onDidChange: Event<void>;
  readonly actions: readonly Action[];
  /** Adds these actions; disposing the result takes them away again. */
  registerActions(actions: readonly Action[]): IDisposable;
}

export const IActionRegistry = createServiceId<IActionRegistry>("actionRegistry");

export class ActionRegistry extends Disposable implements IActionRegistry {
  private readonly _onDidChange = this._register(new Emitter<void>());
  readonly onDidChange = this._onDidChange.event;
  private _actions: readonly Action[] = [];

  get actions() {
    return this._actions;
  }

  registerActions(actions: readonly Action[]) {
    const ids = new Set(this._actions.map((a) => a.id));
    const repeated = actions.find((a) => ids.has(a.id));
    if (repeated) throw new Error(`An action "${repeated.id}" is registered already.`);
    this._actions = [...this._actions, ...actions];
    this._onDidChange.fire();
    return toDisposable(() => {
      this._actions = this._actions.filter((a) => !actions.includes(a));
      this._onDidChange.fire();
    });
  }
}

/** The actions as they stand, re-read when one is registered or taken away. */
export function useActions() {
  const registry = useService(IActionRegistry);
  return useEvent(registry.onDidChange, () => registry.actions);
}
