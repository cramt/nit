import type { ReactNode } from "react";
import { Emitter, type Event } from "../base/event";
import { Disposable } from "../base/lifecycle";
import { BindingProvider } from "../ui/useBinding";
import type { api, ConfigSetting } from "./api";
import { createServiceId } from "./instantiation";
import { useEvent, useService } from "./useService";

/** Your own keys for actions, by action id, in nit's notation ("Mod+j", "C", "g d"). */
export type CustomKeys = Readonly<Record<string, readonly string[]>>;
/** An action as the keyboard knows it: its id, its own keys, and whether hints may name it. */
export type KeyedAction = { id: string; keys: string[]; hidden?: boolean };

/** An action's keys: yours if you set them, else its own. */
export const keysWith = (action: { id: string; keys: string[] }, custom: CustomKeys): readonly string[] =>
  custom[action.id] ?? action.keys;

/**
 * Your keys for actions, kept in config.toml's [keys] table (one `keys.<action id>` entry each),
 * what the server says is wrong with any, and whether the shortcuts sheet is open.
 */
export interface IKeybindingService {
  readonly onDidChange: Event<void>;
  readonly customKeys: CustomKeys;
  /** The config's problem with each binding, by action id. */
  readonly bindingErrors: Readonly<Record<string, string>>;
  readonly isSheetOpen: boolean;
  /** Reads your keys from the config, and moves any kept in browser storage before it there, once. */
  loadBindings(): Promise<void>;
  /** An action's keys: yours if you set them, else its own. */
  getKeys(action: { id: string; keys: string[] }): readonly string[];
  /**
   * Sets an action's keys, or with null puts its own back. The screen changes at once; config.toml's
   * answer then stands, and a refusal puts the keys before it back with the reason beside them.
   */
  setKeys(id: string, keys: readonly string[] | null): Promise<void>;
  /**
   * The key a hint shows when it is written with an action's default key: the key you bound to
   * that action instead, or none if you unbound it. A key no single action owns (r both replies
   * and reloads) and keys of list navigation stay as written.
   */
  resolveBinding(k: string): string | undefined;
  openShortcutsSheet(isOpen?: boolean): void;
}

export const IKeybindingService = createServiceId<IKeybindingService>("keybindingService");

/** What the service asks of nit's server. */
export type KeybindingApi = Pick<typeof api, "configListing" | "setConfig">;
/** Where keys were kept before the config held them (browser storage), so a test can give its own. */
export type OldBindingStorage = { read(): string | null; clear(): void };

export const browserOldBindingStorage = (): OldBindingStorage => ({
  read: () => localStorage.getItem(OLD_STORAGE_KEY),
  clear: () => localStorage.removeItem(OLD_STORAGE_KEY),
});

const CONFIG_PREFIX = "keys.";
const OLD_STORAGE_KEY = "nit.shortcuts";

/** What a binding needs from its config entry. */
type BindingEntry = Pick<ConfigSetting, "value" | "from" | "error">;

/** An entry's keys, unless it has a problem: a bad binding is shown, not used. */
const isUsable = (e: BindingEntry) => !e.error && Array.isArray(e.value) && e.value.every((k) => typeof k === "string");

export class KeybindingService extends Disposable implements IKeybindingService {
  private readonly _onDidChange = this._register(new Emitter<void>());
  readonly onDidChange = this._onDidChange.event;

  private _customKeys: CustomKeys = {};
  private _bindingErrors: Readonly<Record<string, string>> = {};
  private _isSheetOpen = false;

  constructor(
    private readonly _api: KeybindingApi,
    private readonly _actions: { readonly actions: readonly KeyedAction[] },
    private readonly _oldStorage: OldBindingStorage,
  ) {
    super();
  }

  get customKeys() {
    return this._customKeys;
  }

  get bindingErrors() {
    return this._bindingErrors;
  }

  get isSheetOpen() {
    return this._isSheetOpen;
  }

  async loadBindings() {
    const { entries, problems } = await this._api.configListing();
    for (const e of entries) if (e.key.startsWith(CONFIG_PREFIX)) this._take(e.key.slice(CONFIG_PREFIX.length), e);
    // A binding nit refused (no such action, a key it doesn't know) is listed apart, with the reason.
    for (const p of problems)
      if (p.key.startsWith(CONFIG_PREFIX))
        this._take(
          p.key.slice(CONFIG_PREFIX.length),
          null,
          p.line ? `config.toml line ${p.line}: ${p.message}` : p.message,
        );
    this._onDidChange.fire();
    // Keys set before the config held them: each one the config doesn't have yet goes there, once.
    let old: CustomKeys = {};
    try {
      old = JSON.parse(this._oldStorage.read() ?? "{}") ?? {};
    } catch {}
    const moving = Object.entries(old).filter(([id]) => !this._customKeys[id] && !this._bindingErrors[id]);
    const moved = await Promise.all(moving.map(([id, keys]) => this._saveKeys(id, keys)));
    // Kept until nit has answered for every one: a move that never reached it (nit restarting)
    // is tried again on the next load. One it refused has its reason in the sheet and is done.
    if (moved.includes("unreachable")) return;
    try {
      this._oldStorage.clear();
    } catch {}
  }

  getKeys(action: { id: string; keys: string[] }) {
    return keysWith(action, this._customKeys);
  }

  async setKeys(id: string, keys: readonly string[] | null) {
    await this._saveKeys(id, keys);
  }

  /** Sets the keys and says how nit answered: saved, refused (with its reason), or not reached. */
  private async _saveKeys(id: string, keys: readonly string[] | null): Promise<"saved" | "refused" | "unreachable"> {
    let outcome: "saved" | "refused" | "unreachable" = "saved";
    const before = this._customKeys[id];
    const { [id]: _, ...rest } = this._customKeys;
    this._customKeys = keys ? { ...rest, [id]: keys } : rest;
    this._onDidChange.fire();
    try {
      this._take(id, await this._api.setConfig(CONFIG_PREFIX + id, keys));
    } catch (error) {
      // The server names the key first ("keys.x: there's no action…"); the sheet already shows which.
      const reason = (error instanceof Error ? error.message : String(error)).replace(`${CONFIG_PREFIX}${id}: `, "");
      this._take(id, before ? { value: before, from: "user" } : null, reason);
      // The browser's own error when a request never got an answer; nit's refusals are Errors with its words.
      outcome = error instanceof TypeError ? "unreachable" : "refused";
    }
    this._onDidChange.fire();
    return outcome;
  }

  resolveBinding(k: string) {
    const owners = this._actions.actions.filter((a) => !a.hidden && a.keys.includes(k));
    if (owners.length !== 1) return k;
    return this.getKeys(owners[0])[0];
  }

  openShortcutsSheet(isOpen = !this._isSheetOpen) {
    this._isSheetOpen = isOpen;
    this._onDidChange.fire();
  }

  /** What the config says of one binding: its keys if usable, its problem if any. */
  private _take(id: string, entry: BindingEntry | null, error?: string) {
    const { [id]: _, ...rest } = this._customKeys;
    this._customKeys =
      entry && entry.from !== "default" && isUsable(entry) ? { ...rest, [id]: entry.value as string[] } : rest;
    const { [id]: __, ...others } = this._bindingErrors;
    const reason = error ?? entry?.error;
    this._bindingErrors = reason ? { ...others, [id]: reason } : others;
  }
}

/** Your keys, re-read when they change. */
export function useCustomKeys() {
  const keybindings = useService(IKeybindingService);
  return useEvent(keybindings.onDidChange, () => keybindings.customKeys);
}

/** The config's problem with each binding, by action id. */
export function useKeyErrors() {
  const keybindings = useService(IKeybindingService);
  return useEvent(keybindings.onDidChange, () => keybindings.bindingErrors);
}

export function useShortcutsSheetOpen() {
  const keybindings = useService(IKeybindingService);
  return useEvent(keybindings.onDidChange, () => keybindings.isSheetOpen);
}

/** Gives every key hint (ui/Kbd, ui/Tooltip) the key you bound, re-drawn when your keys change. */
export function KeybindingsProvider({ children }: { children: ReactNode }) {
  const keybindings = useService(IKeybindingService);
  const customKeys = useCustomKeys();
  return (
    <BindingProvider resolve={(k) => keybindings.resolveBinding(k)} keys={customKeys}>
      {children}
    </BindingProvider>
  );
}
