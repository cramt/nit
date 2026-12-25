import type { FileDiffMetadata } from "@pierre/diffs";
import { type FileTreeRowDecoration, type GitStatus, preparePresortedFileTreeInput } from "@pierre/trees";
import { FileTree, useFileTree, useFileTreeSearch } from "@pierre/trees/react";
import { detectPlatform } from "@tanstack/react-hotkeys";
import { useEffect, useMemo, useRef } from "react";
import { scheduleAtNextFrame } from "../../base/async";
import { newsPaths } from "../../platform/agentNews";
import { api } from "../../platform/api";
import { IClipboardService } from "../../platform/clipboardService";
import { IDraftsService, isWaiting } from "../../platform/draftsService";
import { fileLink, hostName } from "../../platform/hostLinks";
import type { ServiceAccessor } from "../../platform/instantiation";
import { stats } from "../../platform/lines";
import { INavigationService } from "../../platform/navigationService";
import { INotificationService } from "../../platform/notificationService";
import { mergeQuery, proposalsKey, queryClient, ratingQuery, useMergeCheck, useRating } from "../../platform/query";
import { currentFileOf, IReviewService } from "../../platform/reviewService";
import { getState, setState, useStore } from "../../platform/state";
import { useService, useServices } from "../../platform/useService";
import { IViewedService, listedOf } from "../../platform/viewedService";
import { ChatPlusIn, CheckCircle, Copy, FolderOpen, Link, OpenNewWindow, Page } from "../../ui/icons";
import { type MenuItem, RightClick } from "../../ui/Menu";
import { tree } from "./treeHandles";

const STATUS: Record<FileDiffMetadata["type"], GitStatus> = {
  new: "added",
  deleted: "deleted",
  change: "modified",
  "rename-pure": "renamed",
  "rename-changed": "renamed",
};

/** Every folder above these files, deepest first. */
function foldersOf(paths: readonly string[]) {
  const folders = new Set<string>();
  for (const path of paths) {
    const parts = path.split("/");
    for (let i = 1; i < parts.length; i++) folders.add(parts.slice(0, i).join("/"));
  }
  return [...folders].sort((a, b) => b.length - a.length);
}

/** A folder's row, by its path with the slash or without (one flattened into its parent has none). */
function folderItem(model: ReturnType<typeof useFileTree>["model"], folder: string) {
  const item = model.getItem(`${folder}/`) ?? model.getItem(folder);
  return item && "expand" in item ? item : null;
}

const statusOf = (files: FileDiffMetadata[]) => files.map((f) => ({ path: f.name, status: STATUS[f.type] }));

/** Draft count, then +/−; a viewed file shows a check and greys its counts. Reads the live store. */
function decoration({ item }: { item: { path: string; kind: string } }): FileTreeRowDecoration | null {
  if (item.kind !== "file") return null;
  const s = getState();
  const file = s.files.find((f) => f.name === item.path);
  if (!file) return null;
  const { add, del } = stats(file);
  const viewed = s.viewed.has(item.path);
  const here = s.drafts.filter((d) => d.path === item.path);
  const drafts = here.filter((d) => !d.proposal).length;
  // The co-review's findings that still wait for your answer, apart from your own comments.
  const findings = here.filter(isWaiting).length;
  const merge = queryClient.getQueryData(mergeQuery(s.rev).queryKey);
  const conflict = merge?.conflicts?.some((c) => c.path === item.path);
  // What the rating found here: places outside the change it reaches, code no test uses, a
  // migration dated too early. Orange, like the rating's risk row.
  const rating = queryClient.getQueryData(ratingQuery(s.rev, proposalsKey(s.drafts)).queryKey);
  const risk = rating?.atRisk?.find((r) => r.path === item.path);
  // The last co-review read it: a small accent mark before the counts, what it checked in the
  // title. One it should have read and didn't say it did gets a hollow mark instead.
  const read = s.data?.coreview?.covered.find((c) => c.path === item.path);
  const unread = !!s.data?.coreview?.unread.includes(item.path);
  // Your coding agent changed it, and you haven't looked at that yet. It outranks AI's read mark.
  const news = newsPaths(s).includes(item.path);
  const changedByAgent = news ? "Your agent changed it · " : "";
  // Viewed is the one thing to see at a glance: a solid check replaces the counts.
  const aiRead = read ? ` · AI read it: ${read.note}` : "";
  if (viewed)
    return {
      icon: { name: "nit-viewed", width: 14, height: 14 },
      title: `${changedByAgent}Viewed · +${add} −${del}${aiRead}`,
    };
  // Viewed once, changed since: a hollow mark says "look again".
  if (s.changedSinceViewed.has(item.path))
    return {
      icon: { name: "nit-changed", width: 14, height: 14 },
      title: `${changedByAgent}Changed since you viewed it · +${add} −${del}${aiRead}`,
    };
  const parts = [
    ...(news ? [{ text: "●  ", color: "var(--accent)" }] : []),
    ...(conflict ? [{ text: "!  ", color: "var(--red)" }] : []),
    ...(findings
      ? [{ text: `✦${findings}  `, color: "var(--accent-ink)" }]
      : unread
        ? [{ text: "○  ", color: "var(--orange)" }]
        : read && !news
          ? [{ text: "•  ", color: "var(--accent-ink)" }]
          : []),
    ...(drafts ? [{ text: `${drafts}  `, color: "var(--orange)" }] : []),
    ...(risk?.backdated ? [{ text: "!  ", color: "var(--orange)" }] : []),
    // One mark: what it reaches outside the change, else that no test covers it. The title says both.
    ...(risk?.uses
      ? [{ text: `↗${risk.uses}  `, color: "var(--orange)" }]
      : risk?.untested
        ? [{ text: "◌  ", color: "var(--orange)" }]
        : []),
    ...(add ? [{ text: `+${add}`, color: "var(--green)" }] : []),
    ...(add && del ? [{ text: " " }] : []),
    ...(del ? [{ text: `−${del}`, color: "var(--red)" }] : []),
  ];
  const title = [
    news ? "Your agent changed it" : "",
    conflict ? `Would conflict with ${merge?.base}` : "",
    findings ? `${findings} ${findings === 1 ? "finding" : "findings"} to answer` : "",
    drafts ? `${drafts} pending comments` : "",
    risk?.backdated ? "Migration dated before the base's newest" : "",
    risk?.uses ? `Reaches ${risk.uses} ${risk.uses === 1 ? "place" : "places"} outside the change` : "",
    risk?.untested
      ? `${risk.untested} changed ${risk.untested === 1 ? "declaration" : "declarations"} no test uses`
      : "",
    `+${add} −${del}`,
    read ? `AI read it: ${read.note}` : unread ? "AI didn't say it read it" : "",
  ]
    .filter(Boolean)
    .join(" · ");
  return { text: parts.map((p) => p.text).join(""), parts, title };
}

// The tree draws in its own shadow root; these map it onto nit's tokens and type.
const TREE_STYLE = {
  "--trees-font-family-override": "var(--font-sans)",
  "--trees-font-size-override": "13px",
  "--trees-fg-override": "var(--ink-2)",
  "--trees-fg-muted-override": "var(--ink-3)",
  "--trees-bg-override": "var(--canvas)", // truncation markers paint this over the name
  "--trees-bg-muted-override": "var(--hover)",
  "--trees-accent-override": "var(--accent)",
  "--trees-border-color-override": "var(--line)",
  "--trees-selected-bg-override": "var(--selected)",
  "--trees-selected-fg-override": "var(--ink)",
  "--trees-selected-focused-border-color-override": "transparent",
  "--trees-focus-ring-color-override": "color-mix(in oklch, var(--accent) 70%, transparent)",
  "--trees-git-added-color-override": "var(--green)",
  "--trees-git-modified-color-override": "var(--ink-3)",
  "--trees-git-deleted-color-override": "var(--red)",
  "--trees-git-renamed-color-override": "var(--accent-ink)",
  "--trees-status-added-override": "var(--green)",
  "--trees-status-modified-override": "var(--ink-3)",
  "--trees-status-deleted-override": "var(--red)",
  "--trees-status-renamed-override": "var(--accent-ink)",
  "--trees-padding-inline-override": "6px",
  "--trees-scrollbar-thumb-override": "var(--line-strong)",
} as React.CSSProperties;

/** The tree's marks for a viewed file and one changed since, drawn where the tree's sprite isn't. */
export const ViewedMark = () => (
  <svg viewBox="0 0 16 16" width={14} height={14} className="shrink-0">
    <title>Viewed</title>
    <circle cx="8" cy="8" r="7" fill="var(--green)" />
    <path
      d="M4.9 8.3l2 2 4.2-4.5"
      fill="none"
      stroke="var(--page)"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  </svg>
);
export const ChangedMark = () => (
  <svg viewBox="0 0 16 16" width={14} height={14} className="shrink-0">
    <title>Changed since you viewed it</title>
    <circle cx="8" cy="8" r="6.2" fill="none" stroke="var(--orange)" strokeWidth="1.6" />
    <circle cx="8" cy="8" r="2.4" fill="var(--orange)" />
  </svg>
);

const SPRITE = `<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0" aria-hidden="true" style="position:absolute"><symbol id="nit-viewed" viewBox="0 0 16 16">
<circle cx="8" cy="8" r="7" fill="var(--green)"/>
<path d="M4.9 8.3l2 2 4.2-4.5" fill="none" stroke="var(--page)" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
</symbol><symbol id="nit-changed" viewBox="0 0 16 16">
<circle cx="8" cy="8" r="6.2" fill="none" stroke="var(--orange)" stroke-width="1.6"/>
<circle cx="8" cy="8" r="2.4" fill="var(--orange)"/>
</symbol></svg>`;

// Counts never give way to a long name. Flattened paths keep their useful end
// instead of squeezing every directory into a separate ellipsis.
const TREE_CSS = `
/* The filter box: quiet until focused, a magnifier before the text and the / key after it. */
[data-file-tree-search-container] { position: relative; padding-inline: 8px; margin-block: 2px 6px; }
[data-file-tree-search-input] {
  height: 28px; padding-inline: 28px 30px; border: 0; border-radius: 6px;
  font-family: var(--font-sans); font-size: 13px; color: var(--ink);
  background: var(--field); box-shadow: inset 0 0 0 1px var(--line);
  transition: box-shadow 100ms, background-color 100ms;
}
[data-file-tree-search-input]::placeholder { color: var(--ink-3); }
[data-file-tree-search-input]:hover { background: var(--hover); }
[data-file-tree-search-input]:focus { background: transparent; box-shadow: inset 0 0 0 1px var(--accent), 0 0 0 3px var(--accent-tint); }
[data-file-tree-search-container]::before {
  content: ""; position: absolute; left: 16px; top: 7px; width: 14px; height: 14px;
  background: var(--ink-3); pointer-events: none;
  mask: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.5' stroke-linecap='round'%3E%3Ccircle cx='11' cy='11' r='7'/%3E%3Cpath d='m20 20-3.5-3.5'/%3E%3C/svg%3E") center / contain no-repeat;
}
[data-file-tree-search-container]::after {
  content: "/"; position: absolute; right: 12px; top: 4px;
  display: grid; place-items: center; min-width: 20px; height: 20px; border-radius: 4px;
  font: 500 11px/1 var(--font-sans); color: var(--ink-2); background: var(--field);
  box-shadow: inset 0 0 0 1px var(--line); pointer-events: none;
}
[data-file-tree-search-container]:has(input:focus, input:not(:placeholder-shown))::after { display: none; }
/* With no match the tree falls back to every folder, closed: nit shows its note instead. */
:host(.nit-no-match) [data-file-tree-virtualized-scroll] { display: none; }
/* The tree turns its rows off while it scrolls and just after, so a click then did nothing. */
[data-is-scrolling] [data-type="item"] { pointer-events: auto; }
[data-item-section="content"] { flex: 1 1 0; min-width: 0; }
[data-item-flattened-subitems] { display: flex; min-width: 0; max-width: 100%; gap: 0; font-size: 0; }
[data-item-flattened-subitem] { min-width: 0; font-size: var(--trees-font-size); }
[data-item-flattened-subitem]:nth-last-of-type(n + 3) { display: none; }
[data-item-flattened-subitem]:nth-last-of-type(2) { display: flex; flex: 0 999999 auto; align-items: center; }
[data-item-flattened-subitem]:nth-last-of-type(2):not(:first-of-type)::before {
  content: "… / "; flex: none; white-space: pre;
}
[data-item-flattened-subitem]:nth-last-of-type(2)::after {
  content: " / "; flex: none; white-space: pre;
}
[data-item-flattened-subitem]:last-of-type { display: flex; flex: 0 1 auto; min-width: 4ch; }
[data-item-flattened-subitem] > [data-truncate-container] { min-width: 0; }
[data-item-section="decoration"] { flex: 0 0 auto; overflow: visible; }
[data-item-section="decoration"] > span {
  max-width: none; font-family: var(--font-mono); font-size: 11px; font-variant-numeric: tabular-nums;
  white-space: pre;
}
/* A narrow tree keeps room for the names: the +/− counts give way (the viewed and changed marks stay). */
:host { container-type: inline-size; }
@container (max-width: 260px) { [data-item-section="decoration"] > span { display: none; } }`;

/** Shows a row's file or folder in the system's file manager, named as that system names it. */
function inFileManager(path: string, services: ServiceAccessor): MenuItem {
  return {
    label: detectPlatform() === "mac" ? "Reveal in Finder" : "Open in file manager",
    icon: <FolderOpen />,
    run: () =>
      void api
        .reveal(path)
        .catch((e: unknown) =>
          services.get(INotificationService).error(e instanceof Error ? e.message : "Couldn't open the file manager."),
        ),
  };
}

/** Right-click on a row: a file's actions, or marking a whole folder viewed. */
function treeMenu(target: Element, services: ServiceAccessor): MenuItem[] | null {
  const row = target.closest<HTMLElement>("[data-item-path]");
  const path = row?.dataset.itemPath?.replace(/\/$/, "");
  if (!row || !path) return null;
  const s = getState();
  if (row.dataset.itemType !== "file") {
    const inside = s.files.map((f) => f.name).filter((n) => n.startsWith(`${path}/`));
    const all = inside.length > 0 && inside.every((n) => s.viewed.has(n));
    return [
      {
        label: all ? "Mark folder as not viewed" : `Mark ${inside.length} files as viewed`,
        icon: <CheckCircle />,
        run: () => services.get(IViewedService).markViewed(inside, !all),
      },
      { label: "Copy folder path", icon: <Copy />, run: () => services.get(IClipboardService).copy(path, "the path") },
      inFileManager(path, services),
    ];
  }
  return fileMenu(path, services);
}

/** A changed file's actions, for its row in the tree or in the reading order. */
export function fileMenu(path: string, services: ServiceAccessor): MenuItem[] | null {
  const s = getState();
  const index = s.files.findIndex((f) => f.name === path);
  if (index === -1) return null;
  const open = () => services.get(IReviewService).openFile(index);
  const gh = s.github;
  // By the origin's address, so it needs no sign-in: at the pull request's head when known.
  const host = s.data?.web ?? null;
  const link = host && fileLink(host, path, undefined, gh?.status === "ready" ? gh.pr.headSha : host.commit);
  const on = host ? hostName(host) : "";
  const viewed = s.viewed.has(path);
  return [
    { label: "Open", icon: <Page />, run: open },
    {
      label: viewed ? "Mark as not viewed" : "Mark as viewed",
      icon: <CheckCircle />,
      run: () => services.get(IViewedService).markViewed([path], !viewed),
    },
    {
      label: "Comment on file",
      icon: <ChatPlusIn />,
      keys: "C",
      run: () => {
        open();
        services.get(IDraftsService).startFileComment();
      },
    },
    null,
    { label: "Copy path", icon: <Copy />, run: () => services.get(IClipboardService).copy(path, "the path") },
    inFileManager(path, services),
    ...(link
      ? [
          {
            label: `Copy ${on} link`,
            icon: <Link />,
            run: () => services.get(IClipboardService).copy(link, `the ${on} link`),
          },
          {
            label: `Open on ${on}`,
            icon: <OpenNewWindow />,
            run: () => void window.open(link, "_blank", "noopener"),
          },
        ]
      : []),
  ];
}

/** The review's changed files as a tree (Pierre Trees). Selecting a file opens it. */
export function ChangedTree() {
  const navigation = useService(INavigationService);
  const review = useService(IReviewService);
  const services = useServices();
  const files = useStore((s) => s.files);
  const current = useStore((s) => currentFileOf(s)?.name);
  const viewed = useStore((s) => s.viewed);
  const changedSinceViewed = useStore((s) => s.changedSinceViewed);
  // Which files have drafts, not the drafts: typing in one replaces the list.
  const drafts = useStore((s) => s.drafts.map((d) => d.path).join("\n"));
  const news = useStore((s) => newsPaths(s).join("\n"));
  const merge = useMergeCheck();
  const coreview = useStore((s) => s.data?.coreview?.at);
  const rating = useRating();

  // The files the list shows: the ones set aside (Hide generated, tests…) aren't in the tree.
  const paths = useStore((s) => listedOf(s).shown);
  // The store already keeps files in the tree's own order (lines.inTreeOrder): hand the tree
  // that order prepared, so it skips shaping and sorting the paths again.
  const preparedInput = preparePresortedFileTreeInput(paths);
  const status = useMemo(() => {
    const inTree = new Set(paths);
    return statusOf(files.filter((f) => inTree.has(f.name)));
  }, [files, paths]);
  const { model } = useFileTree({
    preparedInput,
    search: true, // the tree's own filter box: type, ↑↓ through matches, Enter opens, Esc clears
    fileTreeSearchMode: "hide-non-matches",
    labels: { searchPlaceholder: "Filter files" },
    initialExpansion: "open",
    flattenEmptyDirectories: true,
    stickyFolders: true, // a long tree keeps the folders above the top row in view
    itemHeight: 28,
    initialVisibleRowCount: Math.ceil(window.innerHeight / 28), // the first render fills the window
    gitStatus: status,
    renderRowDecoration: decoration,
    unsafeCSS: TREE_CSS,
    icons: { set: "complete", colored: true, spriteSheet: SPRITE },
    onSelectionChange: (paths) => {
      const path = paths.at(-1);
      const s = getState();
      const index = path ? s.files.findIndex((f) => f.name === path) : -1;
      if (index === -1 || (index === s.current && !s.browse)) return;
      review.openFile(index);
      // Hand the keyboard back to the review: nit's single-letter keys would otherwise go to
      // the tree's type-to-find.
      // Picking from the filter box: close it now (closing hands focus to the tree), then let go.
      if (model.isSearchOpen()) model.closeSearch();
      scheduleAtNextFrame(() => {
        if (document.activeElement?.tagName === "FILE-TREE-CONTAINER") (document.activeElement as HTMLElement).blur();
      });
    },
  });

  const search = useFileTreeSearch(model);
  const q = search.value?.trim() ?? "";
  const names = new Set(files.map((f) => f.name));
  // Matches include the folders that hold them; a match means a file.
  const firstMatch = q ? search.matchingPaths.find((p) => names.has(p)) : undefined;
  const none = !!q && !firstMatch;
  // Enter opens the focused row: keep it on a matching file as the query changes.
  useEffect(() => {
    const focused = model.getFocusedPath();
    if (firstMatch && !(focused && names.has(focused) && search.matchingPaths.includes(focused)))
      model.focusPath(firstMatch);
  }, [model, firstMatch, names, search.matchingPaths]);
  useEffect(() => {
    tree.openSearch = () => model.openSearch();
    tree.reveal = (path) => {
      if (!model.getItem(path)) return false;
      if (model.isSearchOpen() || model.getSearchValue()) model.closeSearch();
      const parts = path.split("/");
      for (let i = 1; i < parts.length; i++) {
        const folder = parts.slice(0, i).join("/");
        folderItem(model, folder)?.expand();
      }
      // A click on a folder selects it: the selection goes back to the file. Not while a file
      // outside the diff is open, where selecting a row would open its diff in its place.
      if (!getState().browse) {
        for (const p of model.getSelectedPaths()) if (p !== path) model.getItem(p)?.deselect();
        model.getItem(path)?.select();
      }
      model.focusPath(path);
      model.scrollToPath(path, { focus: false, offset: "center" });
      return true;
    };
    tree.fold = (open) => {
      // Deepest first, so a folder closes (or opens) with the ones inside it already set.
      for (const folder of foldersOf(paths)) {
        const item = folderItem(model, folder);
        if (item) open ? item.expand() : item.collapse();
      }
    };
    return () => {
      tree.openSearch = null;
      tree.reveal = null;
      tree.fold = null;
    };
  }, [model, paths]);
  const searchRepo = () => {
    setState((s) => ({ search: { ...s.search, query: q } }));
    model.closeSearch();
    navigation.openSearch();
  };

  // A new patch (a reload that changed files) replaces the tree's paths and statuses. The tree
  // opens every folder of new paths: the ones you closed are closed again.
  const applied = useRef({ preparedInput, paths }); // the tree was created with it: no reset on mount
  useEffect(() => {
    if (applied.current.preparedInput !== preparedInput) {
      const closed = foldersOf(applied.current.paths).filter((f) => folderItem(model, f)?.isExpanded() === false);
      model.resetPaths({ preparedInput });
      for (const folder of closed) folderItem(model, folder)?.collapse();
    }
    applied.current = { preparedInput, paths };
    model.setGitStatus(status);
  }, [model, preparedInput, paths, status]);

  // Drafts, viewed and AI-read marks live in the decorations, which read the store when drawn.
  // biome-ignore lint/correctness/useExhaustiveDependencies: redraw when either changes
  useEffect(() => {
    model.setComposition(model.getComposition());
  }, [model, viewed, changedSinceViewed, drafts, news, files, merge, coreview, rating]);

  // Keyboard and palette moves select the file in the tree and keep it in view.
  // biome-ignore lint/correctness/useExhaustiveDependencies: files changing can re-add the path
  useEffect(() => {
    if (!current) return;
    for (const p of model.getSelectedPaths()) if (p !== current) model.getItem(p)?.deselect();
    model.getItem(current)?.select();
    model.focusPath(current); // the tree's own focus, so a redraw can't re-select an old row
    model.scrollToPath(current, { focus: false, offset: "nearest" });
  }, [model, current, files]);

  return (
    <RightClick resolve={(target) => treeMenu(target, services)} className="flex min-h-0 flex-1 flex-col">
      <FileTree
        model={model}
        onPointerOver={(e) => {
          const target = e.nativeEvent.composedPath()[0];
          const row = target instanceof Element ? target.closest<HTMLElement>("[data-item-path]") : null;
          if (row?.dataset.itemPath) review.prepareFile(row.dataset.itemPath);
        }}
        className={`min-h-0 ${none ? "nit-no-match h-9 flex-none" : "flex-1"}`}
        style={TREE_STYLE}
      />
      {none ? (
        <p className="px-3.5 pt-0.5 text-caption leading-relaxed text-ink-3">
          No changed file matches “{q}”. {/* Keeps the tree's search box focused, so Esc still clears it. */}
          <button
            type="button"
            onMouseDown={(e) => e.preventDefault()}
            onClick={searchRepo}
            className="text-accent-ink underline-offset-2 hover:underline"
          >
            Search the repository
          </button>
        </p>
      ) : null}
    </RightClick>
  );
}
