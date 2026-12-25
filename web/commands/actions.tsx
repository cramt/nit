import { detectPlatform } from "@tanstack/react-hotkeys";
import { scheduleAtNextFrame } from "../base/async";
import { openAtYourReview, toggleSheet } from "../conversation/sheets";
import { openDocs } from "../docs/links";
import type { DocsPageId } from "../docs/toc";
import type { Action } from "../platform/actionRegistry";
import { barOf } from "../platform/agentNews";
import { IAgentService } from "../platform/agentService";
import { hasDraftToGoTo, IDraftsService, isWaiting } from "../platform/draftsService";
import { IGitHubService } from "../platform/gitHubService";
import { changeLink, hostName } from "../platform/hostLinks";
import type { ServiceAccessor } from "../platform/instantiation";
import { IJobService } from "../platform/jobService";
import { IKeybindingService } from "../platform/keybindingService";
import { ILayoutService, isFilesPanelShown } from "../platform/layoutService";
import { ILicenseService, isAiLockedIn } from "../platform/licenseService";
import { hasLookupLine, ILookupService } from "../platform/lookupService";
import { INavigationService } from "../platform/navigationService";
import { INotificationService } from "../platform/notificationService";
import { conflictsQuery, queryClient } from "../platform/query";
import {
  canPostNow,
  IReviewPostService,
  isPosting,
  onPullRequest as reviewOnPullRequest,
} from "../platform/reviewPostService";
import { currentFileOf, IReviewService, revertHere } from "../platform/reviewService";
import { getState, setState } from "../platform/state";
import { ISuggestionService } from "../platform/suggestionService";
import { LENSES } from "../platform/types";
import { IUpdateService } from "../platform/updateService";
import { hasAdjacentFile, IViewedService } from "../platform/viewedService";
import { doesSplitFit, openLineMenu, pageCode } from "../review/code-view";
import {
  abortMerge,
  canDeleteFile,
  canMoveConflict,
  canMoveFile,
  canTakeBoth,
  canUndo,
  clear as clearPick,
  markResolved,
  moveConflict,
  moveFile,
  openConflicts,
  take,
  takeFile,
  takeSide,
  undo as undoPick,
  wand,
} from "../review/conflicts/session";
import { revealOpenFile } from "../review/files/reveal";
import { tree } from "../review/files/treeHandles";
import { hasPixelDiff } from "../review/images";
import {
  ArrowDown,
  ArrowLeft,
  ArrowUp,
  ArrowUpCircle,
  Book,
  ChatLines,
  ChatPlusIn,
  Check,
  CheckCircle,
  CodeBracketsSquare,
  Crosshair,
  DocMagnifyingGlass,
  EditPencil,
  Enlarge,
  Expand,
  GitCompare,
  GitMerge,
  GitPullRequest,
  KeyCommand,
  List,
  MagicWand,
  More,
  NavArrowDown,
  NavArrowUp,
  OpenNewWindow,
  Page,
  PixelDiff,
  Refresh,
  Search,
  Send,
  Settings,
  SidebarCollapse,
  SidebarExpand,
  Sparks,
  Trash,
  Undo,
  ViewColumns2,
  XmarkCircle,
} from "../ui/icons";

// What acts on the diff in front of you: not from a screen that covers it, where you would write to
// a file you can't see. A file opened outside the review has nothing to comment on either.
const ON_THE_DIFF = new Set([
  "comment",
  "comment-file",
  "viewed",
  "edit-comment",
  "delete-comment",
  "apply-suggestion",
  "revert-change",
  "comment-now",
  "accept-proposal",
  "ask",
  "suggest",
  "reply",
  "resolve",
  "next-change",
  "prev-change",
  "extend-down",
  "extend-up",
  "full-file",
  "imageDiff",
  "reveal",
]);
// What acts on the line the cursor is on, in the diff or in a file outside the review.
const AT_THE_CURSOR = new Set([
  "line-down",
  "line-up",
  "page-down",
  "page-up",
  "half-page-down",
  "half-page-up",
  "definition",
  "references",
  "type-definition",
  "implementations",
  "callers",
  "symbols",
  "open-in-editor",
  "line-menu",
]);
/** A page, as a browser's Space goes: less an eighth, so the lines at the edge stay in sight. */
const PAGE = 0.875;
// Vim's Ctrl+F, B, D and U are free on a Mac; elsewhere the browser's own (find, bookmark, source).
const vimKeys = (k: string) => (detectPlatform() === "mac" ? [k] : []);

/** The code is covered: by the search, or by what an AI pass changed. */
const isCodeCovered = () => getState().searchOpen || (getState().view === "agent" && !getState().browse);

// The conflict view has its own keys; of the review's, only what is about the page itself.
const IN_CONFLICTS = new Set(["settings", "shortcuts", "update", "whats-new"]);
const inConflicts = () => getState().view === "conflicts";

/** The docs' page for where you are: the merge view, search, or the panel that is open. */
function docsHere(): DocsPageId | undefined {
  const s = getState();
  if (inConflicts()) return "merge-conflicts";
  if (s.settingsOpen) return "settings";
  if (s.searchOpen) return "search";
  if (s.prOpen) return "pull-request";
  if (s.agentOpen) return "ai";
  return undefined;
}
/** A write the conflict view makes; the server's reason, when it refuses, is shown. */
const written = (services: ServiceAccessor, write: Promise<void>) =>
  void write.catch((e) => services.get(INotificationService).error(e instanceof Error ? e.message : String(e)));

// A review with nothing in it has no file to act on: only what is about the page itself.
const WITH_NOTHING = new Set([
  "settings",
  "shortcuts",
  "update",
  "whats-new",
  "reload",
  "open-on-host",
  "conflicts",
  "change-base",
]);
const nothingToReview = () => {
  const s = getState();
  return s.data !== null && s.files.length === 0 && !s.browse;
};

/** Whether an action can run right now (the palette lists only these). */
export const available = (a: Action, services: ServiceAccessor) =>
  (!a.when || a.when(services)) &&
  (!nothingToReview() || WITH_NOTHING.has(a.id)) &&
  (!ON_THE_DIFF.has(a.id) || (!isCodeCovered() && !getState().browse)) &&
  (!AT_THE_CURSOR.has(a.id) || !isCodeCovered()) &&
  (!inConflicts() || a.id.startsWith("conflict") || IN_CONFLICTS.has(a.id));

const focusedDraft = () => getState().drafts.find((d) => d.id === getState().focused);
const onPullRequest = () => reviewOnPullRequest(getState());
/** The comment in focus is answered by your coding agent and waits on you. */
const answeredByAgent = () => focusedDraft()?.replies?.at(-1)?.from === "agent";
/** The comment in focus is your coding agent's, answered or still being worked on. */
const withAgent = () => {
  const d = focusedDraft();
  return !!d && (!!d.replies?.length || getState().desk.working.includes(d.id));
};
const focusedThread = () => {
  const gh = getState().github;
  return gh?.status === "ready" ? gh.threads.find((t) => t.id === getState().focused) : undefined;
};

/**
 * An AI action: while AI features are locked (Community) it says so and opens nit Pro in Settings
 * instead. The server decides; this only saves a trip to be told.
 */
function pro(a: Action): Action {
  return {
    ...a,
    get label() {
      return isAiLockedIn(getState()) ? `${a.label} · nit Pro` : a.label;
    },
    run: (services) => {
      const license = services.get(ILicenseService);
      return license.isAiLocked ? license.openProSettings() : a.run(services);
    },
  };
}

/**
 * The page's own actions, registered with the action registry by app/services.ts. Their ids are
 * read from this file when nit is built (crates/nit/src/app/conf.rs), to check the keys you set.
 */
export const actions: Action[] = [
  {
    id: "conflicts",
    group: "Merge conflicts",
    label: "Resolve conflicts",
    keys: [],
    icon: <GitMerge />,
    run: () => openConflicts(),
    when: () => !inConflicts() && !!queryClient.getQueryData(conflictsQuery.queryKey)?.operation,
  },
  {
    id: "conflict-next",
    group: "Merge conflicts",
    label: "Next conflict",
    keys: ["n"],
    icon: <NavArrowDown />,
    run: () => moveConflict(1),
    when: () => inConflicts() && canMoveConflict(),
  },
  {
    id: "conflict-prev",
    group: "Merge conflicts",
    label: "Previous conflict",
    keys: ["p"],
    icon: <NavArrowUp />,
    run: () => moveConflict(-1),
    when: () => inConflicts() && canMoveConflict(),
  },
  {
    id: "conflict-next-file",
    group: "Merge conflicts",
    label: "Next file in conflict",
    keys: ["j"],
    icon: <ArrowDown />,
    run: () => moveFile(1),
    when: () => inConflicts() && canMoveFile(),
  },
  {
    id: "conflict-prev-file",
    group: "Merge conflicts",
    label: "Previous file in conflict",
    keys: ["k"],
    icon: <ArrowUp />,
    run: () => moveFile(-1),
    when: () => inConflicts() && canMoveFile(),
  },
  {
    id: "conflict-ours",
    group: "Merge conflicts",
    label: "Take the current side (ours)",
    keys: ["1"],
    icon: <Check />,
    run: (services) => written(services, takeSide("ours")),
    when: inConflicts,
  },
  {
    id: "conflict-theirs",
    group: "Merge conflicts",
    label: "Take the incoming side (theirs)",
    keys: ["2"],
    icon: <Check />,
    run: (services) => written(services, takeSide("theirs")),
    when: inConflicts,
  },
  {
    id: "conflict-both",
    group: "Merge conflicts",
    label: "Take both sides, current then incoming",
    keys: ["3"],
    icon: <Check />,
    run: () => take("ours-theirs"),
    when: () => inConflicts() && canTakeBoth(),
  },
  {
    id: "conflict-both-reversed",
    group: "Merge conflicts",
    label: "Take both sides, incoming then current",
    keys: ["4"],
    icon: <Check />,
    run: () => take("theirs-ours"),
    when: () => inConflicts() && canTakeBoth(),
  },
  {
    id: "conflict-wand",
    group: "Merge conflicts",
    label: "Resolve what the rules can",
    keys: ["w"],
    icon: <MagicWand />,
    run: (services) => {
      const used = wand();
      const counts = [...new Set(used)].map((rule) => `${used.filter((u) => u === rule).length} ${rule}`);
      services
        .get(INotificationService)
        .notify(
          used.length ? `Rules resolved ${used.length}: ${counts.join(", ")}` : "No rule applies to what is left",
        );
    },
    when: inConflicts,
  },
  {
    id: "conflict-clear",
    group: "Merge conflicts",
    label: "Open the conflict again",
    keys: ["x"],
    icon: <Undo />,
    run: () => clearPick(),
    when: inConflicts,
  },
  {
    id: "conflict-edit",
    group: "Merge conflicts",
    label: "Type the result",
    keys: ["e"],
    icon: <EditPencil />,
    run: () => document.querySelector<HTMLTextAreaElement>("[data-conflict-result]")?.focus(),
    when: inConflicts,
  },
  {
    id: "conflict-undo",
    group: "Merge conflicts",
    label: "Undo the last pick",
    keys: ["u"],
    icon: <Undo />,
    run: () => undoPick(),
    when: () => inConflicts() && canUndo(),
  },
  {
    id: "conflict-delete",
    group: "Merge conflicts",
    label: "Delete the file in conflict",
    keys: ["Backspace"],
    icon: <Trash />,
    run: (services) => written(services, takeFile("delete")),
    when: () => inConflicts() && canDeleteFile(),
  },
  {
    id: "conflict-resolve",
    group: "Merge conflicts",
    label: "Mark the file resolved",
    keys: ["Mod+Enter"],
    icon: <CheckCircle />,
    run: (services) => written(services, markResolved()),
    when: inConflicts,
  },
  {
    // The file list has Abort too; a narrow window has no file list, so this is the way there.
    id: "conflict-abort",
    group: "Merge conflicts",
    label: "Abort the merge…",
    keys: [],
    icon: <XmarkCircle />,
    when: () => inConflicts() && queryClient.getQueryData(conflictsQuery.queryKey)?.operation?.kind === "merge",
    // Aborting drops every resolution made so far: it asks first.
    confirm: "Abort the merge? Your picks are dropped.",
    run: (services) =>
      void abortMerge().catch((e) =>
        services.get(INotificationService).error(e instanceof Error ? e.message : "Couldn't abort the merge."),
      ),
  },
  {
    id: "comment",
    group: "Review",
    label: "Comment on selected lines",
    keys: ["c"],
    icon: <ChatPlusIn />,
    // A picture has no lines to comment on: C comments on the file.
    when: () => !!getState().cursor,
    run: (services) => services.get(IDraftsService).startComment(),
  },
  {
    id: "comment-file",
    group: "Review",
    label: "Comment on file",
    keys: ["C"],
    icon: <ChatLines />,
    run: (services) => services.get(IDraftsService).startFileComment(),
  },
  {
    id: "viewed",
    group: "Review",
    get label() {
      const s = getState();
      const file = s.files[s.current];
      return file && s.viewed.has(file.name) ? "Mark file as not viewed" : "Mark file as viewed";
    },
    keys: ["v"],
    icon: <CheckCircle />,
    run: (services) => services.get(IViewedService).toggleCurrentFileViewed(),
  },
  {
    id: "viewed-all",
    group: "Review",
    label: "Mark every shown file as viewed",
    keys: ["V"],
    icon: <CheckCircle />,
    run: (services) => services.get(IViewedService).markShownViewed(),
  },
  {
    id: "viewed-clear",
    group: "Review",
    label: "Clear every viewed mark",
    keys: ["Mod+Shift+v"],
    icon: <Undo />,
    when: () => getState().viewed.size > 0,
    run: (services) => services.get(IViewedService).clearViewed(),
  },
  {
    id: "next-comment",
    group: "Review",
    label: "Next comment",
    keys: ["]"],
    icon: <NavArrowDown />,
    when: () => hasDraftToGoTo(getState()),
    run: (services) => services.get(IDraftsService).focusAdjacentDraft(1),
  },
  {
    id: "prev-comment",
    group: "Review",
    label: "Previous comment",
    keys: ["["],
    icon: <NavArrowUp />,
    when: () => hasDraftToGoTo(getState()),
    run: (services) => services.get(IDraftsService).focusAdjacentDraft(-1),
  },
  {
    id: "next-finding",
    group: "Review",
    label: "Next finding",
    keys: ["Shift+]"],
    icon: <NavArrowDown />,
    when: () => getState().drafts.some(isWaiting),
    run: (services) => services.get(IDraftsService).focusAdjacentFinding(1),
  },
  {
    id: "prev-finding",
    group: "Review",
    label: "Previous finding",
    keys: ["Shift+["],
    icon: <NavArrowUp />,
    when: () => getState().drafts.some(isWaiting),
    run: (services) => services.get(IDraftsService).focusAdjacentFinding(-1),
  },
  {
    id: "edit-comment",
    group: "Review",
    label: "Edit comment",
    keys: ["e"],
    icon: <EditPencil />,
    when: () => !!focusedDraft(),
    run: (services) => services.get(IDraftsService).editDraft(getState().focused!),
  },
  {
    id: "delete-comment",
    group: "Review",
    label: "Delete comment",
    keys: ["Backspace"],
    icon: <Trash />,
    // A dismissed finding is folded already, and is never posted: there is nothing more to delete.
    when: () => !!focusedDraft() && !focusedDraft()?.proposal?.dismissed,
    run: (services) => services.get(IDraftsService).removeDraft(getState().focused!),
  },
  {
    id: "apply-suggestion",
    group: "Review",
    label: "Apply suggestion to working tree",
    keys: ["a"],
    icon: <CheckCircle />,
    when: () => focusedDraft()?.suggestion != null,
    run: (services) => void services.get(IDraftsService).applySuggestion(getState().focused!),
  },
  {
    id: "revert-change",
    group: "Review",
    label: "Revert this change in the working tree",
    keys: ["Mod+Backspace"],
    icon: <Undo />,
    when: () => !focusedDraft() && !!revertHere(getState()),
    run: (services) => void services.get(IReviewService).revertChange(),
  },
  {
    id: "review",
    group: "Review",
    get label() {
      return onPullRequest() ? "Submit review" : "Review all comments";
    },
    keys: ["Mod+Shift+Enter"],
    icon: <ChatLines />,
    run: () => toggleSheet("review"),
  },
  {
    id: "comment-now",
    group: "Review",
    label: "Comment now",
    keys: ["Alt+Mod+Enter"],
    icon: <Send />,
    // One post at a time: while another is on its way, its button waits too.
    when: () => canPostNow(getState()) && !isPosting(getState()) && !!focusedDraft() && !focusedDraft()?.proposal,
    run: (services) => void services.get(IReviewPostService).commentNow(getState().focused!),
  },
  {
    id: "approve",
    group: "Review",
    label: "Approve…",
    keys: [],
    icon: <CheckCircle />,
    when: onPullRequest,
    run: (services) => {
      services.get(IReviewPostService).setVerdict("APPROVE");
      openAtYourReview();
    },
  },
  {
    id: "request-changes",
    group: "Review",
    label: "Request changes…",
    keys: [],
    icon: <XmarkCircle />,
    when: onPullRequest,
    run: (services) => {
      services.get(IReviewPostService).setVerdict("REQUEST_CHANGES");
      openAtYourReview();
    },
  },
  pro({
    id: "agent-apply",
    group: "Review",
    label: "Apply comments with AI",
    keys: ["Mod+Shift+a"],
    icon: <Sparks />,
    when: () => getState().agent?.state !== "running" && getState().drafts.some((d) => !d.replyTo),
    run: (services) => void services.get(IAgentService).apply(),
  }),
  pro({
    id: "coreview",
    group: "Review",
    label: "Co-review the diff",
    keys: [],
    icon: <Sparks />,
    when: () => getState().agent?.state !== "running" && getState().job?.state !== "running",
    run: (services) => void services.get(IJobService).coreview(),
  }),
  // The same, with a focus: one palette entry each.
  ...LENSES.filter((l) => l.id !== "general").map((l) =>
    pro({
      id: `coreview-${l.id}`,
      group: "Review",
      label: `Co-review for ${l.label.toLowerCase()}`,
      keys: [],
      icon: <Sparks />,
      when: () => getState().agent?.state !== "running" && getState().job?.state !== "running",
      run: (services) => void services.get(IJobService).coreview(l.id),
    }),
  ),
  {
    id: "pull-request",
    group: "Review",
    label: "Pull request",
    keys: ["g p"],
    icon: <GitPullRequest />,
    when: onPullRequest,
    run: () => toggleSheet("pr"),
  },
  pro({
    id: "guide",
    group: "Review",
    // With an order already, it is made again: for the files as they are now.
    get label() {
      return getState().data?.guide ? "Make the reading order again" : "Ask AI for a reading order";
    },
    keys: [],
    icon: <Sparks />,
    when: () => getState().agent?.state !== "running" && getState().job?.state !== "running",
    run: (services) => void services.get(IJobService).guide(),
  }),
  pro({
    id: "learn",
    group: "Review",
    label: "Learn from past reviews",
    keys: [],
    icon: <Sparks />,
    when: () => getState().agent?.state !== "running" && getState().job?.state !== "running",
    run: (services) => void services.get(IJobService).learn(),
  }),
  pro({
    id: "ask",
    group: "Review",
    label: "Ask about these lines",
    keys: ["Mod+i"],
    icon: <Sparks />,
    when: () => !!getState().cursor && !getState().browse,
    run: (services) => services.get(IJobService).startAsk(),
  }),
  {
    id: "accept-proposal",
    group: "Review",
    label: "Accept the proposed comment",
    keys: ["y"],
    icon: <Check />,
    when: () => {
      const draft = focusedDraft();
      return !!draft && isWaiting(draft);
    },
    run: (services) => services.get(IJobService).accept(getState().focused!),
  },
  {
    id: "agent-panel",
    group: "Review",
    label: "AI panel",
    keys: ["Mod+Shift+i"],
    icon: <Sparks />,
    // Always: a first co-review starts from the panel, before there is anything in it.
    run: () => setState({ agentOpen: true }),
  },
  {
    id: "suggest",
    group: "Review",
    label: "Suggest a change to these lines",
    keys: ["Mod+Shift+s"],
    icon: <EditPencil />,
    when: () => getState().cursor?.side === "additions",
    run: (services) => {
      services.get(IDraftsService).startComment();
      const id = getState().editing;
      if (id) void services.get(ISuggestionService).startSuggestion(id);
    },
  },
  {
    id: "search",
    group: "Navigate",
    label: "Search the repository",
    keys: ["Mod+Shift+f"],
    icon: <DocMagnifyingGlass />,
    run: (services) => services.get(INavigationService).openSearch(),
  },
  {
    id: "update",
    group: "View",
    get label() {
      return `Update nit to ${getState().update?.latest ?? ""}`;
    },
    keys: [],
    icon: <ArrowUpCircle />,
    run: (services) => void services.get(IUpdateService).startUpdate(),
    when: () => getState().update !== null,
  },
  {
    id: "whats-new",
    group: "View",
    label: "What's new in nit",
    keys: [],
    icon: <ArrowUpCircle />,
    run: (services) => services.get(IUpdateService).showNotes(null, null),
  },
  {
    id: "change-base",
    group: "Review",
    label: "Change base",
    keys: ["g b"],
    icon: <GitCompare />,
    when: () => getState().data !== null,
    run: () => setState({ palette: "bases" }),
  },
  {
    id: "open-on-host",
    group: "View",
    get label() {
      const host = getState().data?.web;
      return `Open this ${host?.pr ? "pull request" : "branch"} on ${host ? hostName(host) : "its host"}`;
    },
    keys: [],
    icon: <OpenNewWindow />,
    // From the origin's address alone: it needs no sign-in to GitHub.
    when: () => {
      const host = getState().data?.web;
      return !!host && !!changeLink(host);
    },
    run: () => {
      const host = getState().data?.web;
      const link = host && changeLink(host);
      if (link) window.open(link, "_blank", "noopener");
    },
  },
  {
    id: "docs",
    group: "View",
    label: "Docs",
    keys: ["F1"],
    icon: <Book />,
    run: () => openDocs(docsHere()),
  },
  {
    id: "shortcuts",
    group: "View",
    label: "Keyboard shortcuts",
    keys: ["Mod+/"],
    icon: <KeyCommand />,
    run: (services) => services.get(IKeybindingService).openShortcutsSheet(true),
  },
  {
    id: "settings",
    group: "View",
    label: "Theme and appearance",
    keys: ["Mod+,"],
    icon: <Settings />,
    run: () => setState((s) => ({ settingsOpen: !s.settingsOpen })),
  },
  {
    id: "reply",
    group: "Review",
    label: "Reply to thread",
    keys: ["r"],
    icon: <ChatLines />,
    when: () => !!focusedThread(),
    run: (services) => services.get(IDraftsService).startReply(focusedThread()!.id),
  },
  {
    id: "resolve",
    group: "Review",
    label: "Resolve or reopen thread",
    keys: ["x"],
    icon: <CheckCircle />,
    when: () => !!focusedThread(),
    run: (services) => {
      const t = focusedThread()!;
      void services.get(IGitHubService).setThreadResolved(t.id, !t.resolved);
    },
  },
  {
    id: "reply-agent",
    group: "Review",
    label: "Reply to your agent",
    keys: ["r"],
    icon: <ChatLines />,
    when: () => answeredByAgent(),
    run: () => setState((s) => ({ answering: s.focused })),
  },
  {
    id: "resolve-agent",
    group: "Review",
    label: "Resolve the comment your agent has",
    keys: ["x"],
    icon: <CheckCircle />,
    when: () => withAgent(),
    run: (services) => services.get(IDraftsService).removeDraft(focusedDraft()!.id, true),
  },
  {
    id: "undo",
    group: "Review",
    label: "Undo",
    keys: ["Mod+z"],
    icon: <Undo />,
    when: (services) => services.get(INotificationService).canUndo,
    run: (services) => services.get(INotificationService).undoLast(),
  },

  {
    id: "next-file",
    group: "Navigate",
    label: "Next file",
    keys: ["j"],
    icon: <ArrowDown />,
    when: () => hasAdjacentFile(getState(), 1),
    run: (services) => services.get(IViewedService).openAdjacentFile(1),
  },
  {
    id: "prev-file",
    group: "Navigate",
    label: "Previous file",
    keys: ["k"],
    icon: <ArrowUp />,
    when: () => hasAdjacentFile(getState(), -1),
    run: (services) => services.get(IViewedService).openAdjacentFile(-1),
  },
  {
    id: "next-unviewed",
    group: "Navigate",
    label: "Next unviewed file",
    keys: ["J"],
    icon: <ArrowDown />,
    run: (services) => services.get(IViewedService).openNextUnviewed(),
  },
  {
    id: "next-changed-since-viewed",
    group: "Navigate",
    label: "Next file changed since you viewed it",
    keys: ["g v"],
    icon: <ArrowDown />,
    when: () => getState().changedSinceViewed.size > 0,
    run: (services) => services.get(IViewedService).openNextChanged(),
  },
  {
    id: "next-change",
    group: "Navigate",
    label: "Next change",
    keys: ["n"],
    icon: <NavArrowDown />,
    run: (services) => services.get(IReviewService).jumpToChange(1),
  },
  {
    id: "prev-change",
    group: "Navigate",
    label: "Previous change",
    keys: ["p"],
    icon: <NavArrowUp />,
    run: (services) => services.get(IReviewService).jumpToChange(-1),
  },
  {
    id: "filter-files",
    group: "Navigate",
    label: "Filter the file list",
    keys: ["/"],
    icon: <Page />,
    run: (services) => {
      // At once when the tree is on screen, so the letters typed right after / land in the box.
      if (tree.openSearch && isFilesPanelShown(getState())) return tree.openSearch();
      services.get(ILayoutService).showPanel("files", true);
      // The reading-order list has no filter; Go to file covers it there.
      scheduleAtNextFrame(() => (tree.openSearch ? tree.openSearch() : setState({ palette: "files" })));
    },
  },
  {
    id: "files",
    group: "Navigate",
    label: "Go to file",
    keys: ["Mod+p"],
    icon: <Page />,
    run: () => setState({ palette: "files" }),
  },
  {
    id: "line-down",
    group: "Navigate",
    label: "Next line",
    keys: ["ArrowDown"],
    icon: null,
    hidden: true,
    run: (services) => services.get(IReviewService).moveCursor(1),
  },
  {
    id: "line-up",
    group: "Navigate",
    label: "Previous line",
    keys: ["ArrowUp"],
    icon: null,
    hidden: true,
    run: (services) => services.get(IReviewService).moveCursor(-1),
  },
  {
    id: "page-down",
    group: "Navigate",
    label: "Scroll down a page",
    keys: ["Space", "PageDown", ...vimKeys("Control+f")],
    icon: <ArrowDown />,
    run: () => pageCode?.(PAGE),
  },
  {
    id: "page-up",
    group: "Navigate",
    label: "Scroll up a page",
    keys: ["Shift+Space", "PageUp", ...vimKeys("Control+b")],
    icon: <ArrowUp />,
    run: () => pageCode?.(-PAGE),
  },
  {
    id: "half-page-down",
    group: "Navigate",
    label: "Scroll down half a page",
    keys: vimKeys("Control+d"),
    icon: <ArrowDown />,
    run: () => pageCode?.(0.5),
  },
  {
    id: "half-page-up",
    group: "Navigate",
    label: "Scroll up half a page",
    keys: vimKeys("Control+u"),
    icon: <ArrowUp />,
    run: () => pageCode?.(-0.5),
  },
  {
    id: "extend-down",
    group: "Navigate",
    label: "Extend selection down",
    keys: ["Shift+ArrowDown"],
    icon: null,
    hidden: true,
    run: (services) => services.get(IReviewService).moveCursor(1, true),
  },
  {
    id: "extend-up",
    group: "Navigate",
    label: "Extend selection up",
    keys: ["Shift+ArrowUp"],
    icon: null,
    hidden: true,
    run: (services) => services.get(IReviewService).moveCursor(-1, true),
  },

  {
    id: "full-file",
    group: "View",
    label: "Show whole file / fold unchanged",
    keys: ["f"],
    icon: <Expand />,
    run: (services) => {
      const f = currentFileOf(getState());
      if (f) void services.get(IReviewService).showWholeFile(f.name, !getState().fullFiles.has(f.name));
    },
  },
  {
    id: "style",
    group: "View",
    label: "Toggle split / unified",
    keys: ["s"],
    icon: <ViewColumns2 />,
    // Too narrow for two columns, the diff is unified whatever the choice.
    when: doesSplitFit,
    run: (services) => services.get(ILayoutService).toggleDiffStyle(),
  },
  {
    id: "imageDiff",
    group: "View",
    label: "Toggle pixel diff",
    keys: ["d"],
    icon: <PixelDiff />,
    when: () => hasPixelDiff(currentFileOf(getState())),
    run: (services) => services.get(ILayoutService).showImageDiff(),
  },
  {
    id: "sidebar",
    group: "View",
    label: "Toggle file list",
    keys: ["Mod+\\"],
    icon: <SidebarCollapse />,
    run: (services) => services.get(ILayoutService).showPanel("files"),
  },
  {
    id: "agent-news",
    group: "Review",
    label: "Show what your agent changed",
    keys: ["r"],
    icon: <Page />,
    when: () => barOf(getState()) === "changed",
    run: (services) => services.get(IAgentService).showAnswers(),
  },
  // After the code moved underneath the review, this brings it up to the code (refreshCode).
  {
    id: "reload",
    group: "View",
    label: "Reload changes",
    keys: ["r"],
    icon: <Refresh />,
    run: (services) =>
      void (getState().agentNews?.state === "waiting"
        ? services.get(IAgentService).bringIn()
        : services.get(IReviewService).refreshFromCode()),
  },
  {
    id: "outline",
    group: "View",
    label: "Toggle outline",
    keys: ["O"],
    icon: <SidebarExpand />,
    run: (services) => services.get(ILayoutService).showPanel("outline"),
  },
  {
    id: "focus",
    group: "View",
    label: "Toggle focus mode",
    keys: ["z"],
    icon: <Enlarge />,
    // The merge view is its own page, with no review to read.
    when: () => getState().view !== "conflicts",
    run: (services) => services.get(ILayoutService).setFocusMode(),
  },

  {
    id: "reveal",
    group: "Navigate",
    label: "Reveal the open file in the file list",
    keys: ["g f"],
    icon: <Crosshair />,
    run: (services) => revealOpenFile(services),
  },
  {
    id: "coreview-summary",
    group: "Navigate",
    label: "Go to the co-review",
    keys: ["g a"],
    icon: <Sparks />,
    when: () => !!getState().data?.coreview,
    run: (services) => services.get(IJobService).openCoReview(),
  },
  {
    id: "definition",
    group: "Navigate",
    label: "Go to definition",
    keys: ["g d"],
    icon: <CodeBracketsSquare />,
    when: () => hasLookupLine(getState()),
    run: (services) => void services.get(ILookupService).lookUp("definition"),
  },
  {
    id: "references",
    group: "Navigate",
    label: "Find references",
    keys: ["g r"],
    icon: <Search />,
    when: () => hasLookupLine(getState()),
    run: (services) => void services.get(ILookupService).lookUp("references"),
  },
  // Asked of the file's language server; without one the peek says so.
  {
    id: "type-definition",
    group: "Navigate",
    label: "Go to type definition",
    keys: ["g t"],
    icon: <CodeBracketsSquare />,
    when: () => hasLookupLine(getState()),
    run: (services) => void services.get(ILookupService).lookUp("type"),
  },
  {
    id: "implementations",
    group: "Navigate",
    label: "Find implementations",
    keys: ["g i"],
    icon: <Search />,
    when: () => hasLookupLine(getState()),
    run: (services) => void services.get(ILookupService).lookUp("implementations"),
  },
  {
    id: "callers",
    group: "Navigate",
    label: "Find callers",
    keys: ["g c"],
    icon: <Search />,
    when: () => hasLookupLine(getState()),
    run: (services) => void services.get(ILookupService).lookUp("callers"),
  },
  {
    id: "symbols",
    group: "Navigate",
    label: "Go to symbol in file",
    keys: ["@"],
    icon: <List />,
    run: () => setState({ palette: "symbols" }),
  },
  {
    id: "back",
    group: "Navigate",
    label: "Go back",
    keys: ["Mod+["],
    icon: <ArrowLeft />,
    when: (services) => services.get(INavigationService).canGoBack,
    run: (services) => services.get(INavigationService).goBack(),
  },
  {
    id: "open-in-editor",
    group: "Navigate",
    label: "Open in editor",
    keys: ["o"],
    icon: <OpenNewWindow />,
    run: (services) => void services.get(INavigationService).openInEditor(),
  },
  // The right-click menu without the mouse; Shift+F10 is the system's own key for it.
  {
    id: "line-menu",
    group: "Navigate",
    label: "Show the line's actions",
    keys: ["Shift+F10"],
    icon: <More />,
    when: () => hasLookupLine(getState()),
    run: () => openLineMenu(),
  },
];
