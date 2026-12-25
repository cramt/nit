import { Dialog } from "@base-ui/react/dialog";
import { useHotkeyRecorder } from "@tanstack/react-hotkeys";
import { useState } from "react";
import { type Action, useActions } from "../platform/actionRegistry";
import {
  type CustomKeys,
  IKeybindingService,
  keysWith,
  useCustomKeys,
  useKeyErrors,
  useShortcutsSheetOpen,
} from "../platform/keybindingService";
import { useService } from "../platform/useService";
import { Field } from "../ui/Field";
import { IconButton } from "../ui/IconButton";
import { Search, Undo, Xmark } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { fromHotkey, keyLabel } from "../ui/keys";
import { ALWAYS } from "./keyboard";

/** Keys nit keeps for itself outside the action list. */
const RESERVED: Record<string, string> = { Escape: "Esc", "?": "the palette" };

/** Which action (or nit itself) already uses a key, if one does. */
function takenBy(key: string, id: string, custom: CustomKeys, actions: readonly Action[]) {
  if (ALWAYS.has(key)) return "a key that works everywhere";
  if (RESERVED[key]) return RESERVED[key];
  return actions.find((a) => a.id !== id && keysWith(a, custom).includes(key))?.label ?? null;
}

/**
 * One action's keys. A click records a new key: Esc cancels, and a key another action uses is
 * refused, saying which. The keys that work everywhere (⌘K, ⌘⇧F…) can't be changed.
 */
function Binding({ action }: { action: Action }) {
  const keybindings = useService(IKeybindingService);
  const actions = useActions();
  const custom = useCustomKeys();
  const keys = keysWith(action, custom);
  const fixed = action.keys.some((k) => ALWAYS.has(k));
  const saved = useKeyErrors()[action.id];
  const changed = !!custom[action.id] || !!saved;
  const [refused, setError] = useState<string | null>(null);
  // The recorder's refusal first; else what config.toml says is wrong with this binding.
  const error = refused ?? saved ?? null;
  const recorder = useHotkeyRecorder({
    validate: (h) => {
      const by = takenBy(fromHotkey(h), action.id, custom, actions);
      return by ? `${keyLabel(fromHotkey(h))} is ${by}` : true;
    },
    onReject: (r) => setError(r.message ?? "That key can't be a shortcut"),
    onRecord: (h) => {
      void keybindings.setKeys(action.id, [fromHotkey(h)]);
      setError(null);
    },
    onCancel: () => setError(null),
  });
  return (
    <div className="flex min-h-7 items-center gap-2" data-recording={recorder.isRecording || undefined}>
      <span className="min-w-0 flex-1 truncate text-body text-ink-2">{action.label}</span>
      {error ? (
        <span title={error} className="max-w-[45%] truncate text-caption text-red">
          {error}
        </span>
      ) : null}
      {changed ? (
        <IconButton label="Put the original key back" onClick={() => keybindings.setKeys(action.id, null)}>
          <Undo />
        </IconButton>
      ) : null}
      <button
        type="button"
        // Not `disabled`: a disabled button takes no pointer, so its title would never show.
        aria-disabled={fixed || undefined}
        onClick={(e) => {
          if (fixed) return;
          if (recorder.isRecording) return recorder.cancelRecording();
          // The recorder skips keys typed into a field: take focus from the filter first.
          e.currentTarget.focus();
          recorder.startRecording();
        }}
        title={fixed ? "This key is fixed: it has to work everywhere, so it can't be changed" : undefined}
        aria-label={`${action.label}: ${keys.map(keyLabel).join(" or ") || "no key"}. ${
          fixed ? "This key can't be changed" : "Change the key"
        }`}
        className={`flex h-6 min-w-16 shrink-0 items-center justify-end gap-1 rounded-chip px-1 outline-none ${
          recorder.isRecording
            ? "inset-ring inset-ring-accent"
            : fixed
              ? "cursor-default opacity-45"
              : "hover:bg-hover focus-visible:inset-ring focus-visible:inset-ring-accent"
        }`}
      >
        {recorder.isRecording ? (
          <span className="px-1 text-caption text-accent-ink">Press keys…</span>
        ) : keys.length ? (
          keys.map((k) => <Kbd key={k} k={k} />)
        ) : (
          <span className="px-1 text-caption text-ink-3">None</span>
        )}
      </button>
    </div>
  );
}

const GROUPS = ["Review", "Navigate", "View", "Merge conflicts"] as const;

/**
 * Every shortcut in one list, by group, each changeable where it stands: the cheat sheet and the
 * place to rebind (⌘/, or "Keyboard shortcuts" in the palette).
 */
export function ShortcutsSheet() {
  const keybindings = useService(IKeybindingService);
  const open = useShortcutsSheetOpen();
  const actions = useActions();
  const [filter, setFilter] = useState("");
  const errors = useKeyErrors();
  if (!open) return null;
  // A binding for an id no action has (renamed, or mistyped in config.toml) has no row of its own.
  const stray = Object.entries(errors).filter(([id]) => !actions.some((a) => a.id === id));
  const q = filter.trim().toLowerCase();
  const shown = actions.filter(
    (a) => !q || a.label.toLowerCase().includes(q) || a.keys.some((k) => k.toLowerCase() === q),
  );
  return (
    <Dialog.Root
      open
      onOpenChange={(o) => {
        // Esc while recording cancels the recording, not the sheet.
        if (!o && document.querySelector("[data-recording]")) return;
        if (!o) setFilter("");
        keybindings.openShortcutsSheet(o);
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-[oklch(0_0_0/0.28)]" />
        <Dialog.Popup
          data-modal
          className="fixed top-[10vh] inset-x-0 mx-auto z-50 flex max-h-[80vh] w-[min(560px,calc(100vw-32px))] flex-col overflow-hidden rounded-window bg-overlay shadow-modal outline-none"
        >
          <header className="flex shrink-0 items-center gap-2 px-4 pt-3 pb-2">
            <Dialog.Title className="shrink-0 text-title font-medium text-ink">Keyboard shortcuts</Dialog.Title>
            <Field
              icon={<Search />}
              className="ml-2 min-w-0 flex-1"
              // Typing narrows the list as soon as the sheet is open.
              autoFocus
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder="Filter by name or key"
              aria-label="Filter shortcuts"
              spellCheck={false}
            />
            <Dialog.Close
              render={
                <IconButton label="Close" keys="Esc">
                  <Xmark />
                </IconButton>
              }
            />
          </header>
          <div className="min-h-0 flex-1 overflow-y-auto px-4 pb-4">
            {GROUPS.map((g) => {
              const rows = shown.filter((a) => a.group === g);
              return rows.length ? (
                <section key={g} className="pt-3">
                  <h3 className="pb-1 text-caption font-medium text-ink-3">{g}</h3>
                  {rows.map((a) => (
                    <Binding key={a.id} action={a} />
                  ))}
                </section>
              ) : null;
            })}
            {shown.length ? null : <p className="py-8 text-center text-body text-ink-3">No shortcut matches.</p>}
            {stray.map(([id, why]) => (
              <p key={id} className="pt-3 text-caption text-red">
                <code>keys.{id}</code>: {why}
              </p>
            ))}
            <p className="pt-4 text-caption text-ink-3">
              Also: <Kbd k="Esc" /> closes what's open, <Kbd k="?" /> lists every command.
            </p>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
