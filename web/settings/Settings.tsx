import { Dialog } from "@base-ui/react/dialog";
import { Popover } from "@base-ui/react/popover";
import { HotkeysProvider, useHotkeys } from "@tanstack/react-hotkeys";
import { useQuery } from "@tanstack/react-query";
import { type ReactNode, type RefObject, useEffect, useEffectEvent, useRef, useState } from "react";
import icon from "../assets/icon.svg";
import { docsUrl, openDocs } from "../docs/links";
import { api } from "../platform/api";
import { IKeybindingService } from "../platform/keybindingService";
import { INotificationService } from "../platform/notificationService";
import { claudeAuthQuery, codexAuthQuery, commandsQuery, githubAccountQuery, queryClient } from "../platform/query";
import { type State, setState, useStore } from "../platform/state";
import { useService } from "../platform/useService";
import { Field } from "../ui/Field";
import { IconButton } from "../ui/IconButton";
import {
  ArrowUpRight,
  BadgeCheck,
  Bell,
  Book,
  Code,
  GitCompare,
  HalfMoon,
  InfoCircle,
  KeyCommand,
  Link,
  NavArrowLeft,
  NavArrowRight,
  Page,
  PlugTypeA,
  Search,
  Sparks,
  Terminal,
  WarningTriangle,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { POPUP } from "../ui/Menu";
import { Tooltip } from "../ui/Tooltip";
import { refreshConfig, useConfig } from "./SettingsConfig";
import { Find, Select } from "./SettingsControls";
import {
  About,
  Ai,
  Appearance,
  authStatus,
  Commands,
  Connections,
  Diff,
  engineReady,
  Languages,
  Mcp,
  Notifications,
  Pro,
  runsWith,
} from "./SettingsPages";
import { useSettingsRepo } from "./SettingsRepo";

type PageId =
  | "appearance"
  | "diff"
  | "notifications"
  | "ai"
  | "mcp"
  | "languages"
  | "connections"
  | "commands"
  | "about"
  | "pro";

/**
 * The pages in the order the list shows them, each under its group's name. About and nit Pro have
 * no group: they stand at the foot of the list.
 */
const PAGES: { id: PageId; group?: string; title: string; icon: ReactNode; body: ReactNode }[] = [
  { id: "appearance", group: "General", title: "Appearance", icon: <HalfMoon />, body: <Appearance /> },
  { id: "diff", group: "General", title: "Diff", icon: <GitCompare />, body: <Diff /> },
  { id: "notifications", group: "General", title: "Notifications", icon: <Bell />, body: <Notifications /> },
  { id: "ai", group: "Tools", title: "AI", icon: <Sparks />, body: <Ai /> },
  { id: "mcp", group: "Tools", title: "MCP", icon: <PlugTypeA />, body: <Mcp /> },
  { id: "languages", group: "Tools", title: "Languages", icon: <Code />, body: <Languages /> },
  { id: "connections", group: "Tools", title: "Connections", icon: <Link />, body: <Connections /> },
  { id: "commands", group: "Tools", title: "Commands", icon: <Terminal />, body: <Commands /> },
  { id: "about", title: "About", icon: <InfoCircle />, body: <About /> },
  { id: "pro", title: "nit Pro", icon: <BadgeCheck />, body: <Pro /> },
];
const GROUPS = [...new Set(PAGES.flatMap((p) => p.group ?? []))];

// The icon is quieter than the name until the row is the page shown or under the pointer.
const NAV_ITEM =
  "group/item flex h-7 shrink-0 items-center gap-2 rounded-control px-2 text-left text-body font-medium text-ink-2 hover:bg-hover hover:text-ink aria-[current=page]:bg-selected aria-[current=page]:text-ink [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:text-ink-3 hover:[&_svg]:text-ink-2 aria-[current=page]:[&_svg]:text-ink";

/**
 * Keyboard shortcuts, in the list of pages after Commands: not a page but its own sheet, which
 * opens over Settings (Esc there comes back here).
 */
function ShortcutsLink() {
  const keybindings = useService(IKeybindingService);
  return (
    <button type="button" onClick={() => keybindings.openShortcutsSheet(true)} className={NAV_ITEM}>
      <KeyCommand />
      <span className="min-w-0 flex-1 truncate">Keyboard shortcuts</span>
      <Kbd k="Mod+/" quiet />
    </button>
  );
}

/** The docs, after Keyboard shortcuts: the site, in a tab of its own, at its page on Settings. */
function DocsLink() {
  return (
    <a href={docsUrl("settings")} target="_blank" rel="noopener" className={NAV_ITEM}>
      <Book />
      <span className="min-w-0 flex-1 truncate">Docs</span>
      <Kbd k="F1" quiet />
    </a>
  );
}

/** The page a link into Settings ("Sign in to GitHub") lands on. */
const PAGE_OF: Record<State["settingsSection"], PageId> = {
  appearance: "appearance",
  diff: "diff",
  reviewer: "ai",
  github: "connections",
  commands: "commands",
  license: "pro",
};

/** The pages that want something from you, each as a dot beside its name in the sidebar. */
function useAttention(open: boolean): Partial<Record<PageId, string>> {
  const p = useStore((s) => s.prefs);
  const license = useStore((s) => s.license);
  const claude = useQuery({ ...claudeAuthQuery, enabled: open }).data ?? null;
  const codex = useQuery({ ...codexAuthQuery, enabled: open }).data ?? null;
  const { review } = useSettingsRepo();
  const github = useQuery({ ...githubAccountQuery(review), enabled: open }).data;
  // Another agent's sign-in is its own: only a missing command is nit's to point out.
  const runs = runsWith(p, claude, codex);
  const ai =
    runs === "acp"
      ? { ok: !!p.acpAgent || !!p.acpCommand.trim(), text: "The agent has no command" }
      : runs === "nit"
        ? {
            ok: !claude || !codex || engineReady(p, claude, codex),
            text: "No API key is saved",
          }
        : runs === "claude"
          ? authStatus("Claude Code", claude, p.auth === "apiKey")
          : authStatus("Codex", codex, p.codexAuth === "apiKey");
  return {
    ai: ai.ok ? undefined : ai.text,
    connections: github && !github.login ? "GitHub isn't signed in" : undefined,
    pro: license?.edition.edition === "community" ? "AI features are off" : undefined,
  };
}

/**
 * config.toml, at the foot of the list of pages: a click opens it in your editor. When nit found
 * something wrong in it, a red mark beside it says so and its popover says what, by line.
 */
function ConfigFile() {
  const notifications = useService(INotificationService);
  const config = useConfig();
  if (!config) return null;
  const open = () =>
    api.openConfig().then(
      () => notifications.info("Opened config.toml in your editor"),
      (e) => notifications.error(e instanceof Error ? e.message : "Couldn't open config.toml."),
    );
  return (
    <div className="flex shrink-0 items-center gap-0.5">
      <Tooltip label={`Open ${config.file} in your editor`} side="top">
        <button
          type="button"
          aria-label="Open the settings file"
          onClick={() => void open()}
          className="flex h-7 min-w-0 flex-1 items-center gap-2 rounded-control px-2 text-left text-body font-medium text-ink-2 transition hover:bg-hover hover:text-ink active:scale-97 [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:text-ink-3"
        >
          <Page />
          <span className="min-w-0 flex-1 truncate font-mono text-caption @max-[720px]/settings:hidden">
            config.toml
          </span>
          <ArrowUpRight className="text-ink-3 @max-[720px]/settings:hidden" />
        </button>
      </Tooltip>
      {config.problems.length ? (
        <Popover.Root>
          <Popover.Trigger
            openOnHover
            delay={150}
            closeDelay={80}
            aria-label={`${config.problems.length} problems in the settings file`}
            className="flex size-7 shrink-0 items-center justify-center rounded-control text-red hover:bg-hover"
          >
            <WarningTriangle width={14} height={14} />
          </Popover.Trigger>
          <Popover.Portal>
            <Popover.Positioner side="top" align="start" sideOffset={6} collisionPadding={12} className="z-[60]">
              <Popover.Popup className={`${POPUP} w-[min(320px,calc(100vw-24px))] p-1`}>
                <ul>
                  {config.problems.map((p) => (
                    <li key={`${p.key}:${p.line}:${p.message}`} className="flex gap-2 px-2 py-1.5 text-caption">
                      <span className="w-9 shrink-0 font-mono text-micro text-ink-3 tabular-nums">
                        {p.line ? `:${p.line}` : ""}
                      </span>
                      <span className="min-w-0 text-ink-2">
                        {p.key ? <span className="font-mono text-micro text-ink">{p.key} </span> : null}
                        {p.message}
                      </span>
                    </li>
                  ))}
                </ul>
              </Popover.Popup>
            </Popover.Positioner>
          </Popover.Portal>
        </Popover.Root>
      ) : null}
    </div>
  );
}

/**
 * Settings' own keys, in a scope that has the keyboard to itself while Settings is open: none of
 * the review's keys or the palette's reach past it. Up and down walk the pages from the search
 * field and from the list; Esc clears a search before it closes Settings; ⌘, closes it again.
 * Mounted inside the dialog, so its targets exist when it registers.
 */
function Keys({
  side,
  search,
  pages,
  typed,
  clear,
  walk,
  close,
}: {
  side: RefObject<HTMLElement | null>;
  search: RefObject<HTMLInputElement | null>;
  pages: RefObject<HTMLElement | null>;
  typed: boolean;
  clear: () => void;
  walk: (d: number, focus: boolean) => void;
  close: () => void;
}) {
  // One registration a key: from the list focus moves with the page, from the search field it stays.
  const step = (d: number) => () => walk(d, !!pages.current?.contains(document.activeElement));
  // In the capture phase: the dialog stops arrow keys on their way up, and would close on Esc.
  const inSide = { target: side, ignoreInputs: false, capture: true } as const;
  const keybindings = useService(IKeybindingService);
  useHotkeys([
    { hotkey: "Mod+,", callback: close, options: { ignoreInputs: false } },
    { hotkey: "F1", callback: () => openDocs("settings"), options: { ignoreInputs: false } },
    // The key the Keyboard shortcuts link shows: Settings holds the keyboard, so it is bound here too.
    { hotkey: "Mod+/", callback: () => keybindings.openShortcutsSheet(true), options: { ignoreInputs: false } },
    { hotkey: "ArrowDown", callback: step(1), options: inSide },
    { hotkey: "ArrowUp", callback: step(-1), options: inSide },
    // Before the dialog hears it: the first Esc empties the field, the next one closes Settings.
    {
      hotkey: "Escape",
      callback: clear,
      options: { target: search, ignoreInputs: false, capture: true, enabled: typed, stopPropagation: true },
    },
  ]);
  return null;
}

/**
 * Settings: a page of its own with the pages listed at the left and one
 * page at a time in a centred column, each a few cards of one-line rows. Typing in the search
 * shows the matching rows of every page at once. Every change applies at once and is saved for
 * every review. In a narrow window the list of pages becomes a menu in a bar across the top.
 */
export function SettingsDialog({
  standalone,
}: {
  /**
   * Settings as its own page (`/settings`): always open, and closing it leaves the page. Its
   * page is in that address (`?page=`), as a review's Settings has it in the review's.
   */
  standalone?: { close: () => void; page?: string; go: (page: string) => void };
} = {}) {
  const open = useStore((s) => s.settingsOpen) || !!standalone;
  // The page is part of the address, so Back, Forward and a reload keep it.
  const stored = useStore((s) => s.settingsPage);
  const wanted = standalone ? standalone.page : stored;
  const page: PageId = PAGES.find((p) => p.id === wanted)?.id ?? "appearance";
  const goStandalone = standalone?.go;
  const setPage = (id: PageId) => (goStandalone ? goStandalone(id) : setState({ settingsPage: id }));
  const [filter, setFilter] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const pages = useRef<HTMLElement>(null);
  const side = useRef<HTMLElement>(null);
  const query = filter.trim().toLowerCase();
  const attention = useAttention(open);

  // Closed any way (Back too), the next time starts with every page.
  useEffect(() => {
    if (!open) setFilter("");
  }, [open]);

  // Every answer is asked for as Settings opens, so no page arrives late.
  const { review } = useSettingsRepo();
  useEffect(() => {
    if (!open) return;
    for (const q of [commandsQuery(review), githubAccountQuery(review), claudeAuthQuery, codexAuthQuery])
      void queryClient.prefetchQuery(q as Parameters<typeof queryClient.prefetchQuery>[0]);
  }, [open, review]);

  // The file may have been edited by hand since: read it as Settings opens. A save made here or in
  // another window reads it again once it lands (platform/preferencesService.ts).
  useEffect(() => {
    if (open) refreshConfig();
  }, [open]);

  // Opened at a page ("Sign in to GitHub"): show it, once.
  const section = useStore((s) => s.settingsSection);
  const openAt = useEffectEvent((at: Exclude<typeof section, "appearance">) => {
    setPage(PAGE_OF[at]);
    setFilter("");
    setState({ settingsSection: "appearance" });
  });
  useEffect(() => {
    if (open && section !== "appearance") openAt(section);
  }, [open, section]);

  const community = useStore((s) => s.license?.edition.edition === "community");
  const go = (id: PageId) => {
    setPage(id);
    setFilter("");
  };
  const close = () => {
    if (standalone) return standalone.close();
    setState({ settingsOpen: false });
    setFilter("");
  };
  /** What every row that opens a page shares. */
  const item = (id: PageId) => ({
    id: `settings-nav-${id}`,
    type: "button" as const,
    tabIndex: page === id ? 0 : -1,
    "aria-current": !query && page === id ? ("page" as const) : undefined,
    onClick: () => go(id),
  });
  /** The page before or after this one; from the list itself, focus goes with it. */
  const walk = (d: number, focus: boolean) => {
    const next = PAGES[(PAGES.findIndex((p) => p.id === page) + d + PAGES.length) % PAGES.length].id;
    go(next);
    if (focus) document.getElementById(`settings-nav-${next}`)?.focus();
  };

  return (
    <Dialog.Root
      open={open}
      // Settings fills the window, so no press is outside it. Without this, a click while a theme
      // cross-fades lands on the fade's snapshot of the page, which the dialog takes for outside.
      disablePointerDismissal
      onOpenChange={(o) => {
        if (!o) close();
      }}
    >
      <Dialog.Portal>
        {/* No backdrop and no transition: it is a page, and ⌘, is pressed too often to wait for one. */}
        <Dialog.Popup
          data-modal
          initialFocus={search}
          className="@container/settings fixed inset-0 z-50 bg-canvas outline-none"
        >
          <Dialog.Title className="sr-only">Settings</Dialog.Title>
          <HotkeysProvider scope="settings" exclusive>
            <Keys
              side={side}
              search={search}
              pages={pages}
              typed={!!filter}
              clear={() => setFilter("")}
              walk={walk}
              close={close}
            />
          </HotkeysProvider>
          <div className="flex size-full flex-col @[720px]/settings:flex-row">
            <aside
              ref={side}
              className="flex shrink-0 items-center gap-1.5 px-3 py-2 @[720px]/settings:w-[236px] @[720px]/settings:flex-col @[720px]/settings:items-stretch @[720px]/settings:gap-0 @[720px]/settings:py-3"
            >
              <header className="flex h-7 shrink-0 items-center gap-1 @[720px]/settings:mb-3">
                <IconButton label="Close Settings" keys="Esc" onClick={close}>
                  <NavArrowLeft />
                </IconButton>
                <span className="text-body font-semibold text-ink @max-[720px]/settings:hidden">Settings</span>
              </header>
              <div className="shrink-0 @[720px]/settings:hidden">
                <Select
                  label="Page"
                  value={page}
                  options={PAGES.map((p) => ({ value: p.id, label: p.title }))}
                  onChange={go}
                />
              </div>
              <Field
                icon={<Search />}
                className="min-w-0 flex-1 @[720px]/settings:mb-3 @[720px]/settings:flex-none"
                ref={search}
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                placeholder="Search settings"
                aria-label="Search settings"
                spellCheck={false}
                autoComplete="off"
              />
              {/* In a narrow window only the settings file is left of this, in the bar. */}
              <nav
                ref={pages}
                aria-label="Settings pages"
                className="flex min-h-0 flex-1 flex-col overflow-y-auto @max-[720px]/settings:contents"
              >
                {GROUPS.map((group) => (
                  <div key={group} className="mb-4 flex shrink-0 flex-col gap-px @max-[720px]/settings:hidden">
                    <div className="flex h-6 items-center px-2 text-caption font-medium text-ink-3">{group}</div>
                    {PAGES.filter((p) => p.group === group).map((p) => (
                      <button key={p.id} {...item(p.id)} className={NAV_ITEM}>
                        {p.icon}
                        <span className="min-w-0 flex-1 truncate">{p.title}</span>
                        {attention[p.id] ? (
                          <span title={attention[p.id]} className="size-1.5 shrink-0 rounded-full bg-orange">
                            <span className="sr-only">{attention[p.id]}</span>
                          </span>
                        ) : null}
                      </button>
                    ))}
                  </div>
                ))}
                <div className="mt-auto flex shrink-0 flex-col gap-px @max-[720px]/settings:contents">
                  <span className="contents @max-[720px]/settings:hidden">
                    <button {...item("about")} className={NAV_ITEM}>
                      <InfoCircle />
                      <span className="min-w-0 flex-1 truncate">About</span>
                    </button>
                    <ShortcutsLink />
                    <DocsLink />
                  </span>
                  <ConfigFile />
                  {community ? (
                    <button
                      {...item("pro")}
                      className="mt-2 flex shrink-0 flex-col gap-1 rounded-card bg-surface p-3 text-left inset-ring inset-ring-line transition-colors hover:bg-hover aria-[current=page]:bg-selected @max-[720px]/settings:hidden"
                    >
                      <span className="flex items-center gap-2">
                        <img src={icon} alt="" width={20} height={20} className="size-5 shrink-0" />
                        <span className="min-w-0 flex-1 truncate text-body font-semibold text-ink">Upgrade to Pro</span>
                        <NavArrowRight width={14} height={14} className="shrink-0 text-ink-3" />
                      </span>
                      <span className="text-caption text-pretty text-ink-2">
                        Co-review, questions on any line and a reading order.
                      </span>
                    </button>
                  ) : (
                    <button {...item("pro")} className={`${NAV_ITEM} @max-[720px]/settings:hidden`}>
                      <BadgeCheck />
                      <span className="min-w-0 flex-1 truncate">nit Pro</span>
                    </button>
                  )}
                </div>
              </nav>
            </aside>
            <main
              key={query ? "search" : page}
              className="group/main min-h-0 min-w-0 flex-1 overflow-y-auto bg-page ring ring-line @[720px]/settings:my-2 @[720px]/settings:mr-2 @[720px]/settings:rounded-window"
            >
              <div className="mx-auto flex w-full max-w-[672px] flex-col gap-10 px-4 pt-6 pb-24 @[720px]/settings:pt-16">
                <Find value={query}>
                  {query
                    ? PAGES.map((p) => (
                        <div key={p.id} className="contents">
                          {p.body}
                        </div>
                      ))
                    : PAGES.find((p) => p.id === page)?.body}
                </Find>
                {query ? (
                  <p className="px-4 py-12 text-center text-body text-ink-3 group-has-data-row/main:hidden">
                    No setting matches “{filter.trim()}”
                  </p>
                ) : null}
              </div>
            </main>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
