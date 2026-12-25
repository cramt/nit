import { HotkeysProvider, useHotkeys } from "@tanstack/react-hotkeys";
import { useMemo } from "react";
import { toggleSheet } from "../conversation/sheets";
import { type Action, useActions } from "../platform/actionRegistry";
import { IDraftsService } from "../platform/draftsService";
import { keysWith, useCustomKeys, useShortcutsSheetOpen } from "../platform/keybindingService";
import { ILookupService } from "../platform/lookupService";
import { INavigationService } from "../platform/navigationService";
import { INotificationService } from "../platform/notificationService";
import { getState, setState, useStore } from "../platform/state";
import { ISuggestionService } from "../platform/suggestionService";
import { useEvent, useService, useServices } from "../platform/useService";
import { conflictKeysNow, onDidChangeConflictData } from "../review/conflicts/session";
import { toHotkey } from "../ui/keys";
import { available } from "./actions";

/** nit's keyboard on TanStack Hotkeys: the scopes, and which keys each one owns. */

/** The keys the always-on shortcuts own; the review's list leaves them out. */
export const ALWAYS = new Set(["Mod+k", "Mod+p", "Mod+Shift+Enter", "Mod+Shift+f"]);

/** Esc in the review: closes the nearest thing open, one at a time. */
function closeNearest(navigation: INavigationService, lookups: ILookupService) {
  const s = getState();
  if (s.overlay) setState({ overlay: null });
  else if (s.asking) setState({ asking: null });
  else if (s.peek) lookups.closePeek();
  else if (s.marking) setState({ marking: false });
  else if (s.browse) navigation.goBack();
  else if (s.view === "agent" || s.view === "conflicts") setState({ view: "review" });
  else if (s.anchor || s.focused) setState({ anchor: null, focused: null });
  else if (s.focusMode) setState({ focusMode: false });
  // Last: the cursor line itself, so a line you clicked doesn't stay marked. It goes quiet, as a
  // click elsewhere makes it, and keeps its place: c, g d and the rest still act on it.
  else if (s.cursor && s.cursor !== s.quietCursor) setState({ quietCursor: s.cursor, anchor: null });
}

/**
 * A modal dialog has the page (a sign-in, an expanded hover): its keys aren't the review's under
 * it. nit marks its own (`data-modal`, ui/modal.test.ts): Base UI gives a popover and a toast
 * role=dialog too, and neither takes the page. One closing has let go already.
 */
const isModalOpen = () => document.querySelector("[data-modal]:not([data-ending-style])") !== null;

/**
 * Keys the browser has a use for (⌘[ goes Back, out of nit; Shift+F10 opens its own menu): taken
 * whenever the review's keys are, and where their action can't act, said so instead.
 */
const RESERVED = new Map([
  ["back", "Nothing to go back to"],
  ["line-menu", "No line here to show actions for"],
]);

/** Whether this screen draws the review sheet, the search and the side panels: not the merge view or an empty review. */
const hasPanels = (s: { view: string; files: unknown[] }) => s.view !== "conflicts" && s.files.length > 0;

/** The review's own keys: every action, Esc, and ? for the palette. Never while typing in a field. */
function ReviewKeys({ enabled }: { enabled: boolean }) {
  const navigation = useService(INavigationService);
  const lookups = useService(ILookupService);
  const notifications = useService(INotificationService);
  const services = useServices();
  const custom = useCustomKeys();
  const actions = useActions();
  // Toggle split turns on and off with the pane's width, which isn't in the store: a change of it
  // draws this again, and the keys below are read afresh.
  // So do the merge view's, with the conflict list and files the query cache holds.
  useEvent(onDidChangeConflictData, conflictKeysNow);
  // Every key an action takes (yours where you set one), with its actions in the order they're listed.
  const byKey = useMemo(() => {
    const map = new Map<string, Action[]>();
    for (const a of actions)
      for (const k of keysWith(a, custom)) if (!ALWAYS.has(k)) map.set(k, [...(map.get(k) ?? []), a]);
    return map;
  }, [actions, custom]);
  const keys = [...byKey.keys()];
  // The first action for this key that applies right now: r replies on a thread, and reloads otherwise.
  const actionFor = (k: string) => byKey.get(k)?.find((a) => available(a, services));
  // Which keys have an action that applies now, as one string the store can compare; none while
  // the review's keys are off.
  const live = useStore(() => (enabled ? keys.map((k) => (actionFor(k) ? "1" : "0")).join("") : ""));
  const on = (k: string) => live[keys.indexOf(k)] === "1";
  const reservedFor = (k: string) => RESERVED.get(byKey.get(k)?.find((a) => RESERVED.has(a.id))?.id ?? "");
  useHotkeys(
    [
      ...keys.map((k) => ({
        hotkey: toHotkey(k),
        callback: () => {
          if (isModalOpen()) return;
          const action = actionFor(k);
          if (action) action.run(services);
          else {
            const why = reservedFor(k);
            if (why) notifications.info(why);
          }
        },
        options: { enabled: on(k) || (enabled && reservedFor(k) !== undefined) },
      })),
      // Delete does what Backspace does (deletes the focused comment).
      {
        hotkey: "Delete",
        callback: () => {
          if (!isModalOpen()) actionFor("Backspace")?.run(services);
        },
        options: { enabled: on("Backspace") },
      },
      { hotkey: "Escape", callback: () => closeNearest(navigation, lookups) },
      { hotkey: "?", callback: () => setState({ palette: "all" }) },
    ],
    { ignoreInputs: true },
  );
  return null;
}

/**
 * Keys that work wherever focus is, even typing: the palette (⌘K, ⌘P), the review sheet and search
 * (not from a composer), and Esc for an open composer or side sheet. Silk sheets only hear keys
 * from inside themselves, so their Esc is here.
 */
function AlwaysKeys() {
  const draftsService = useService(IDraftsService);
  const navigation = useService(INavigationService);
  const editing = useStore((s) => s.editing !== null);
  // The merge view and an empty review draw no review sheet and no search: their keys stay off.
  const panels = useStore(hasPanels);
  const closes = useStore((s) => !s.palette && (s.agentOpen || s.prOpen || s.editing !== null || s.searchOpen));
  const togglePalette = () => setState((s) => ({ palette: s.palette ? null : "all" }));
  useHotkeys(
    [
      { hotkey: "Mod+K", callback: togglePalette },
      { hotkey: "Mod+P", callback: togglePalette },
      {
        hotkey: "Mod+Shift+Enter",
        callback: () => toggleSheet("review"),
        options: { enabled: panels && !editing },
      },
      {
        hotkey: "Mod+Shift+F",
        callback: () => (getState().searchOpen ? navigation.closeSearch() : navigation.openSearch()),
        options: { enabled: panels && !editing },
      },
      {
        hotkey: "Escape",
        // An open composer first (it closes even after focus has left it), then a side sheet, then
        // the search, wherever focus is.
        callback: () => {
          const s = getState();
          if (s.editing !== null && !s.searchOpen) draftsService.finishEditing();
          else if (s.agentOpen || s.prOpen) setState({ agentOpen: false, prOpen: false });
          else navigation.closeSearch();
        },
        options: { enabled: closes, ignoreInputs: true },
      },
    ],
    { ignoreInputs: false },
  );
  return null;
}

/** While a suggestion is typed into the diff: ⌘↵ keeps it and Esc drops it, ahead of Pierre's editor. */
function SuggestKeys() {
  const suggestions = useService(ISuggestionService);
  useHotkeys(
    [
      { hotkey: "Mod+Enter", callback: () => suggestions.finishSuggestion(true) },
      { hotkey: "Escape", callback: () => suggestions.finishSuggestion(false) },
    ],
    { capture: true, ignoreInputs: false },
  );
  return null;
}

/**
 * nit's keyboard, in scopes: keys that work everywhere, the review's own (off while the palette,
 * a composer, a sheet, search or settings has the keyboard), and the suggestion editor's, which
 * takes the keyboard to itself while it is open. A key a component handled itself (the palette's
 * arrows, the composer's ⌘K) is left to it.
 */
export function Shortcuts() {
  const suggesting = useStore((s) => s.suggesting !== null);
  const sheet = useShortcutsSheetOpen();
  // A panel the screen doesn't draw (the review sheet's flag set from the address in the merge
  // view, say) takes no keys from it.
  const reviewHasKeys =
    useStore(
      (s) =>
        !(
          s.palette ||
          s.signIn ||
          s.editing ||
          s.settingsOpen ||
          (hasPanels(s) && (s.reviewOpen || s.searchOpen || s.agentOpen || s.prOpen))
        ),
    ) && !sheet;
  return (
    <>
      <AlwaysKeys />
      <HotkeysProvider scope="review" enabled={reviewHasKeys}>
        <ReviewKeys enabled={reviewHasKeys} />
      </HotkeysProvider>
      <HotkeysProvider scope="suggesting" exclusive enabled={suggesting}>
        <SuggestKeys />
      </HotkeysProvider>
    </>
  );
}
