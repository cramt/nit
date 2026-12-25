import { Dialog } from "@base-ui/react/dialog";
import { useDebouncedValue } from "@tanstack/react-pacer/debouncer";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { type ReactNode, useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { IActionRegistry } from "../platform/actionRegistry";
import { api } from "../platform/api";
import { IBaseService } from "../platform/baseService";
import { type BaseChoice, baseChoices, baseLabel, baseName, UNCOMMITTED } from "../platform/bases";
import { IKeybindingService } from "../platform/keybindingService";
import { stats } from "../platform/lines";
import { INavigationService } from "../platform/navigationService";
import { useOutline } from "../platform/query";
import { currentFileOf } from "../platform/reviewService";
import { getState, type State, setState, useStore } from "../platform/state";
import { useEvent, useService, useServices } from "../platform/useService";
import { fuzzyMatch, paintMatches } from "../ui/fuzzyMatch";
import {
  Code,
  CodeBracketsSquare,
  EditPencil,
  GitBranch,
  GitCompare,
  KeyCommand,
  NumberedListLeft,
  Page,
  Search,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { basename, dirname } from "../ui/paths";
import { Spinner } from "../ui/Spinner";
import { available } from "./actions";

type Opened = NonNullable<State["palette"]>;
type Item = {
  id: string;
  /** For a row under Recent: the id it stands for. */
  remember?: string;
  group: string;
  label: string;
  hint?: string;
  meta?: ReactNode;
  keys?: string[];
  icon: ReactNode;
  run: () => void;
  /** Asked on the row before it runs (`Action.confirm`). */
  confirm?: string;
  /** A line of code: shown in mono, cut where it runs out of room, with `hint` (its place) kept whole at the row's end. */
  code?: boolean;
  /** The row closes the palette itself, or keeps it open to show what it is doing. */
  keepsOpen?: boolean;
};

export function Palette() {
  const mode = useStore((s) => s.palette);
  if (!mode) return null;
  return <PaletteWindow mode={mode} />;
}

const RECENT_KEY = "nit-palette-recent";
const MAX_RECENT = 5;
/** The changed files listed before anything is typed. */
const FILE_ROWS = 500;
/** What you last ran from the palette, newest first. Kept per browser: a convenience, not state. */
function recent(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}
function remember(id: string) {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify([id, ...recent().filter((x) => x !== id)].slice(0, MAX_RECENT)));
  } catch {}
}

type Mode = "all" | "files" | "commands" | "symbols" | "repo" | "line" | "bases";

/**
 * What the search row says once a prefix (or ⌘P) narrows the palette: the mode's name in a chip,
 * its icon in place of the magnifier, and what to type. The prefix lights up in the footer too.
 */
const MODES: Partial<Record<Mode, { name: string; icon: ReactNode; placeholder: string; prefix?: string }>> = {
  files: { name: "Files", icon: <Page />, placeholder: "Go to file… (name:120 for a line)" },
  commands: { name: "Commands", icon: <KeyCommand />, placeholder: "Run a command…", prefix: ">" },
  symbols: { name: "Symbols", icon: <CodeBracketsSquare />, placeholder: "A name in this file…", prefix: "@" },
  repo: { name: "Definitions", icon: <Code />, placeholder: "A name's exact spelling…", prefix: "#" },
  line: { name: "Go to line", icon: <NumberedListLeft />, placeholder: "A line number…", prefix: ":" },
  bases: { name: "Base", icon: <GitCompare />, placeholder: "A branch or commit…" },
};
const IDENTIFIER = /^[A-Za-z_$][\w$]*$/;
/** How many lines of the repository's text plain typing lists; the search screen has the rest. */
const CODE_ROWS = 8;
/** How many bases are listed before anything is typed; typing finds the rest. */
const BASE_ROWS = 100;
/** The groups plain typing lists under their names, after what matched by name. */
const HEADED = new Set(["Repository", "Definitions", "In the code", "Removed by this change", "Search"]);
/** A group's name without what it says of where it looked: "In the code · main, as on disk". */
const groupName = (group: string) => group.split(" · ")[0];

/**
 * One box, as in an editor: a file name (changed files first, then the rest of the repo, `:120`
 * to land on a line), `>` commands, `@` symbols in this file, `#` definitions across the repo,
 * `:` a line in this file.
 */
function parse(query: string, opened: Opened): { mode: Mode; needle: string; line?: number } {
  // A branch's name can start with any of the prefixes.
  if (opened === "bases") return { mode: "bases", needle: query.trim() };
  if (query.startsWith(">")) return { mode: "commands", needle: query.slice(1).trim() };
  if (query.startsWith("@")) return { mode: "symbols", needle: query.slice(1) };
  if (query.startsWith("#")) return { mode: "repo", needle: query.slice(1).trim() };
  if (/^:\d*$/.test(query)) return { mode: "line", needle: "", line: Number(query.slice(1)) || undefined };
  const at = /^(.*?):(\d+)$/.exec(query);
  const mode = opened === "symbols" ? "all" : opened;
  return at ? { mode, needle: at[1], line: Number(at[2]) } : { mode, needle: query };
}

function PaletteWindow({ mode: opened }: { mode: Opened }) {
  const navigation = useService(INavigationService);
  const services = useServices();
  const files = useStore((s) => s.files);
  const current = useStore((s) => currentFileOf(s));
  // What is searched, said in the headings: this branch's folder as it is on disk, and the base.
  const branch = useStore((s) => s.data?.branch ?? "");
  const base = useStore((s) => s.data?.base ?? "");
  const rev = useStore((s) => s.data?.rev ?? "");
  const outline = useOutline(current?.name, current?.prevName);
  const [query, setQuery] = useState(opened === "symbols" ? "@" : "");
  const deferred = useDeferredValue(query);
  const { mode, needle } = parse(deferred, opened);
  // The header follows each key at once; the list follows the deferred text.
  const typedMode = parse(query, opened).mode;
  const [active, setActive] = useState(0);
  // The row asking its question (`Item.confirm`); moving off it or typing takes the question back.
  const [asking, setAsking] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  // The rest of the repo, and definitions by name, come from nit's index as you type: asked once
  // typing pauses, the last answer on screen meanwhile. What's already here filters at once.
  const [asked] = useDebouncedValue(needle, { wait: 120 });
  const { data: repoFiles, isPlaceholderData: repoFilesOld } = useQuery({
    queryKey: ["palette-files", asked],
    queryFn: () => api.files(asked).catch(() => []),
    enabled: (mode === "all" || mode === "files") && asked.length >= 2,
    placeholderData: keepPreviousData,
  });
  const from = useMemo(() => {
    const { cursor, browse } = getState();
    if (browse) return { path: browse.path, side: "additions" as const, line: browse.line };
    return current
      ? { path: current.name, side: cursor?.side ?? ("additions" as const), line: cursor?.line ?? 1 }
      : null;
  }, [current]);
  const definitions = useQuery({
    queryKey: ["palette-definitions", asked, from?.path],
    queryFn: () => (from ? api.definition(from, { name: asked }).then((r) => r.results) : []),
    // Plain typing asks too: a name typed with no prefix is as likely a name in the code as a file.
    enabled: (mode === "repo" || mode === "all") && !!from && asked.length >= 2 && IDENTIFIER.test(asked),
    placeholderData: keepPreviousData,
  });
  // The repository's text, as the search screen reads it: the first lines that hold what was typed.
  const code = useQuery({
    queryKey: ["palette-code", asked],
    queryFn: () =>
      api.search(asked, false, false).then(
        (r) => r.matches.slice(0, CODE_ROWS),
        () => [],
      ),
    enabled: mode === "all" && asked.trim().length >= 3,
    placeholderData: keepPreviousData,
  });
  // The search reads the folder as it is on disk: lines the change removed are only on the base.
  const removed = useQuery({
    queryKey: ["palette-removed", asked, rev],
    queryFn: () => api.searchRemoved(asked).catch(() => []),
    enabled: mode === "all" && asked.trim().length >= 3,
    placeholderData: keepPreviousData,
  });

  const bases = useQuery({ queryKey: ["bases"], queryFn: api.bases, enabled: opened === "bases", gcTime: 0 });
  // A base picked here is being changed to: no second pick is offered until the page leaves.
  const baseService = useService(IBaseService);
  const changingTo = useEvent(baseService.onDidChangeChanging, () =>
    opened === "bases" ? baseService.changingTo : null,
  );
  const github = useStore((s) => s.github);

  /**
   * The rows `text` finds. `fresh`: only answers from nit's index for this very text (the list on
   * screen keeps the last answer meanwhile).
   */
  const build = (text: string, fresh: boolean): { list: Item[]; marks: Map<string, number[]> } => {
    const { mode, needle, line } = parse(text, opened);
    if (mode === "bases") {
      const item = (c: Pick<BaseChoice, "base" | "note"> & { group: string; label?: string }): Item => {
        // The base the review has: picking it only closes the palette.
        const isCurrent = c.base === bases.data?.base;
        return {
          id: `base:${c.base}`,
          group: c.group,
          label: c.label ?? (c.base === UNCOMMITTED ? "Uncommitted changes" : baseName(c.base)),
          hint: c.note,
          icon: c.base === UNCOMMITTED ? <EditPencil /> : <GitBranch />,
          meta: isCurrent ? <span className="text-caption text-ink-3">Current</span> : undefined,
          keepsOpen: !isCurrent,
          run: () => {
            if (isCurrent) return;
            const changing = services.get(IBaseService);
            void changing.changeBase(c.base);
            // The palette says the base is changing until the page leaves; a pick that couldn't
            // start (a suggestion is open) closes it, for the toast that says why.
            if (changing.changingTo === null) setState({ palette: null });
          },
        };
      };
      const choices = bases.data ? baseChoices(bases.data, github).map(item) : [];
      if (!needle) return { list: choices.slice(0, BASE_ROWS), marks: new Map() };
      const found = fuzzyMatch(choices, needle, (it) => it.label, 60);
      const marks = new Map(found.map(({ item, positions }) => [`${item.id}|l`, positions]));
      // The very name typed, before names that only hold it.
      const isNamed = (it: Item) => it.id === `base:${needle}`;
      const list = found.map((r) => r.item).sort((a, b) => Number(isNamed(b)) - Number(isNamed(a)));
      // A commit, a tag, or a branch the list doesn't have: nit says when there is none.
      if (!list.some(isNamed) && bases.data)
        list.push(item({ base: needle, group: "Branches", label: `Compare with “${needle}”` }));
      return { list, marks };
    }
    const answered = (old: boolean) => !fresh || (asked === needle && !old);
    const fileItems: Item[] = files.map((f, i) => {
      const { add, del } = stats(f);
      return {
        id: `file:${f.name}`,
        group: "Changed files",
        label: basename(f.name),
        hint: dirname(f.name).replace(/\/$/, ""),
        icon: <Page />,
        meta: (
          <span className="font-mono text-micro tabular-nums text-ink-3">
            {add ? <span className="text-green">+{add}</span> : null}{" "}
            {del ? <span className="text-red">−{del}</span> : null}
          </span>
        ),
        run: () => (line ? void navigation.goToLine(i, "additions", line) : navigation.goToFile(i)),
      };
    });
    const repoItem = (path: string): Item => ({
      id: `open:${path}`,
      group: "Repository",
      label: basename(path),
      hint: dirname(path).replace(/\/$/, ""),
      icon: <Page />,
      run: () => navigation.openLocation({ path, line: line ?? 1 }),
    });
    const actionItems: Item[] = services
      .get(IActionRegistry)
      .actions.filter((a) => !a.hidden && a.id !== "files" && available(a, services))
      .map((a) => ({
        id: a.id,
        group: a.group,
        label: a.label,
        keys: [...services.get(IKeybindingService).getKeys(a)],
        icon: a.icon,
        run: () => a.run(services),
        confirm: a.confirm,
      }));
    const none = new Map<string, number[]>();

    if (mode === "line") {
      const browse = getState().browse;
      const index = getState().current;
      const name = browse ? basename(browse.path) : current ? basename(current.name) : null;
      if (!name || !line) return { list: [], marks: none };
      return {
        list: [
          {
            id: `line:${line}`,
            group: "Go to line",
            label: `Go to line ${line}`,
            hint: name,
            icon: <CodeBracketsSquare />,
            run: () =>
              browse ? setState({ browse: { ...browse, line } }) : void navigation.goToLine(index, "additions", line),
          },
        ],
        marks: none,
      };
    }
    const definitionItems = (): Item[] =>
      (answered(definitions.isPlaceholderData) && IDENTIFIER.test(needle) ? (definitions.data ?? []) : []).map(
        (loc) => ({
          id: `def:${loc.path}:${loc.line}`,
          group: "Definitions",
          label: needle,
          hint: `${loc.path}:${loc.line}`,
          icon: <CodeBracketsSquare />,
          meta: loc.kind ? <span className="text-micro text-ink-3">{loc.kind}</span> : undefined,
          run: () => navigation.openLocation(loc),
        }),
      );
    if (mode === "repo") return { list: definitionItems(), marks: none };

    const symbolItems: Item[] = (outline?.new ?? []).map((sym) => ({
      id: `sym:${sym.line}:${sym.name}`,
      group: "Symbols",
      label: sym.name,
      hint: sym.kind,
      icon: <CodeBracketsSquare />,
      meta: <span className="font-mono text-micro text-ink-3">:{sym.line}</span>,
      run: () => void navigation.revealSymbol(sym, "additions"),
    }));
    if (!needle) {
      if (mode === "symbols") return { list: symbolItems, marks: none };
      if (mode === "files") {
        if (fileItems.length <= FILE_ROWS) return { list: fileItems, marks: none };
        // A big review's every file would be a list nobody scrolls: the first, and the way to the rest.
        const group = `Changed files · ${FILE_ROWS} of ${fileItems.length.toLocaleString()}, type to find the rest`;
        return { list: fileItems.slice(0, FILE_ROWS).map((it) => ({ ...it, group })), marks: none };
      }
      if (mode === "commands") return { list: actionItems, marks: none };
      // Nothing typed: what you ran last, then every command.
      const known = new Map([...fileItems, ...actionItems].map((it) => [it.id, it]));
      const recents = recent().flatMap((id) => {
        const it = known.get(id) ?? (id.startsWith("open:") ? repoItem(id.slice(5)) : null);
        return it ? [{ ...it, id: `recent:${it.id}`, group: "Recent", remember: it.id }] : [];
      });
      return { list: [...recents, ...actionItems], marks: none };
    }
    const pool =
      mode === "symbols"
        ? symbolItems
        : mode === "files"
          ? fileItems
          : mode === "commands"
            ? actionItems
            : [...actionItems, ...fileItems];
    // Files match on dir/name; the hits split back onto the two spans for painting.
    const matched = (it: Item) => (mode !== "symbols" && it.hint ? `${it.hint}/${it.label}` : it.label);
    const found = fuzzyMatch(pool, needle, matched, 60);
    const marks = new Map<string, number[]>();
    for (const { item, positions } of found) {
      const cut = mode !== "symbols" && item.hint ? item.hint.length + 1 : 0;
      marks.set(
        `${item.id}|l`,
        positions.filter((p) => p >= cut).map((p) => p - cut),
      );
      if (cut)
        marks.set(
          `${item.id}|h`,
          positions.filter((p) => p < cut - 1),
        );
    }
    // Then the rest of the repo, in the order nit's index ranks them.
    const changed = new Set(files.map((f) => f.name));
    const elsewhere =
      (mode === "all" || mode === "files") && answered(repoFilesOld)
        ? (repoFiles ?? []).filter((p) => !changed.has(p))
        : [];
    if (mode !== "all") return { list: [...found.map((r) => r.item), ...elsewhere.map(repoItem)], marks };
    // Plain typing is the whole repository: its files by name, where the name is declared, and
    // the lines that hold the text. A file whose own name holds what was typed comes before the
    // code; one that only resembles it comes after, so a name in the code isn't under files
    // that merely share its letters.
    const plain = (text: string) => text.toLowerCase().replace(/[^a-z0-9]/g, "");
    const typed = plain(needle);
    const named = (path: string) => !!typed && plain(basename(path)).includes(typed);
    const where = new Set(definitions.data?.map((loc) => `${loc.path}:${loc.line}`));
    const lines: Item[] = (answered(code.isPlaceholderData) ? (code.data ?? []) : [])
      .filter((m) => !where.has(`${m.path}:${m.line}`))
      .map((m) => ({
        id: `code:${m.path}:${m.line}`,
        group: branch ? `In the code · ${branch}, as on disk` : "In the code",
        label: m.text.trim().slice(0, 160),
        hint: `${m.path}:${m.line}`,
        code: true,
        icon: <Code />,
        run: () => navigation.openLocation({ path: m.path, line: m.line }),
      }));
    const gone: Item[] = (answered(removed.isPlaceholderData) ? (removed.data ?? []) : []).flatMap((m) => {
      const index = files.findIndex((f) => f.name === m.path || f.prevName === m.path);
      return index === -1
        ? []
        : [
            {
              id: `code:removed:${m.path}:${m.line}`,
              group: base ? `Removed by this change · was on ${base}` : "Removed by this change",
              label: m.text.trim().slice(0, 160),
              hint: `${m.path}:${m.line}`,
              code: true,
              icon: <Code />,
              run: () => void navigation.goToLine(index, "deletions", m.line),
            },
          ];
    });
    const everywhere: Item = {
      id: "search-repo",
      group: "Search",
      label: `Search the repository for “${needle.trim()}”`,
      keys: [...services.get(IKeybindingService).getKeys({ id: "search", keys: ["Mod+Shift+f"] })],
      icon: <Search />,
      run: () => {
        setState({ search: { query: needle.trim(), regex: false, caseSensitive: false } });
        navigation.openSearch();
      },
    };
    return {
      list: [
        ...found.map((r) => r.item),
        ...elsewhere.filter(named).map(repoItem),
        ...definitionItems(),
        ...lines,
        ...gone,
        ...elsewhere.filter((p) => !named(p)).map(repoItem),
        ...(needle.trim().length >= 3 ? [everywhere] : []),
      ],
      marks,
    };
  };
  const result = build(deferred, false);
  const items = result.list;
  useLayoutEffect(() => paintMatches("nit-palette", listRef.current, result.marks), [result]);
  useEffect(() => () => void CSS.highlights?.delete("nit-palette"), []);

  const close = () => setState({ palette: null });
  const run = (it: Item | undefined) => {
    if (!it || changingTo) return;
    if (it.confirm && asking !== it.id) return setAsking(it.id);
    if (!it.keepsOpen) close();
    const id = it.remember ?? it.id;
    if (!/^(sym|line|def|code|base):/.test(id) && id !== "search-repo") remember(id);
    it.run();
  };
  // Enter goes by the text in the box, not a list drawn for earlier text or from an older answer:
  // the row you're on if this text still finds it, else what it finds first.
  const enter = () => {
    const now = build(query, true).list;
    run(now.find((it) => it.id === items[active]?.id) ?? now[0]);
  };
  const move = (d: number) => {
    if (!items.length) return;
    const next = (active + d + items.length) % items.length;
    setActive(next);
    setAsking(null);
    document.getElementById(`palette-${next}`)?.scrollIntoView({ block: "nearest" });
  };

  // Group headers when not searching: search results are one ranked list, then the rest of the repo.
  const grouped = !needle || mode === "symbols" || mode === "repo" || mode === "line";

  return (
    <Dialog.Root
      open
      onOpenChange={(open, details) => {
        if (open) return;
        // Esc on a row asking its question takes the question back; the palette stays.
        if (asking && details.reason === "escape-key") {
          details.cancel();
          return setAsking(null);
        }
        close();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-[oklch(0_0_0/0.28)]" />
        <Dialog.Popup
          data-modal
          aria-label={mode === "files" ? "Go to file" : mode === "bases" ? "Change base" : "Command palette"}
          initialFocus={inputRef}
          className="fixed top-[13vh] inset-x-0 mx-auto z-50 flex max-h-[min(520px,70vh)] w-[620px] max-w-[calc(100vw-32px)] flex-col overflow-hidden rounded-window bg-overlay shadow-modal outline-none"
        >
          <div className="flex h-12 shrink-0 items-center gap-2.5 px-4 shadow-hairline-b">
            {/* The mode the query is in, as soon as its first character says so. */}
            <span className="flex size-4 shrink-0 items-center justify-center text-ink-3 [&_svg]:size-4">
              {MODES[typedMode]?.icon ?? <Search />}
            </span>
            {MODES[typedMode] ? (
              <span className="flex h-5 shrink-0 items-center rounded-chip bg-accent-tint px-1.5 text-caption font-medium text-accent-ink">
                {MODES[typedMode]?.name}
              </span>
            ) : null}
            <input
              ref={inputRef}
              // Focus in the same frame the palette opens, so keys typed right after ⌘K land here
              // (the dialog's own initial focus can arrive a few hundred ms later).
              // biome-ignore lint/a11y/noAutofocus: the palette exists to type into
              autoFocus
              role="combobox"
              aria-expanded
              aria-controls="palette-list"
              aria-activedescendant={items[active] && !changingTo ? `palette-${active}` : undefined}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setActive(0);
                setAsking(null);
              }}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) move(1);
                else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) move(-1);
                else if (e.key === "Enter") enter();
                else return;
                e.preventDefault();
              }}
              placeholder={MODES[typedMode]?.placeholder ?? "Search files and commands…"}
              className="h-full min-w-0 flex-1 bg-transparent text-reading text-ink outline-none placeholder:text-ink-3"
            />
            <Kbd k="Esc" quiet />
          </div>

          <div
            id="palette-list"
            ref={listRef}
            role="listbox"
            tabIndex={-1}
            className="min-h-0 flex-1 overflow-y-auto p-1.5"
          >
            {changingTo ? (
              <output className="flex items-center justify-center gap-2 px-4 py-10 text-ink-2">
                <Spinner />
                Changing the base to {baseLabel(changingTo)}…
              </output>
            ) : null}
            {(changingTo ? [] : items).map((it, i) => (
              <div key={it.id}>
                {(grouped || HEADED.has(groupName(it.group))) && (i === 0 || items[i - 1].group !== it.group) ? (
                  <div className={`px-2.5 pb-1 text-caption font-medium text-ink-3 ${i ? "pt-3" : "pt-1.5"}`}>
                    {it.group}
                  </div>
                ) : null}
                {/* biome-ignore lint/a11y/useKeyWithClickEvents: the combobox input owns the keyboard (arrows + Enter) */}
                <div
                  id={`palette-${i}`}
                  role="option"
                  tabIndex={-1}
                  aria-selected={i === active}
                  onMouseMove={() => {
                    if (i === active) return;
                    setActive(i);
                    setAsking(null);
                  }}
                  onClick={() => run(it)}
                  className="group flex h-9 cursor-default items-center gap-2.5 rounded-control px-2.5 aria-selected:bg-selected"
                >
                  <span className="flex size-4 shrink-0 items-center justify-center text-ink-3 group-aria-selected:text-ink">
                    {it.icon}
                  </span>
                  {asking === it.id ? (
                    <span className="shrink-0 truncate font-medium text-red-ink">{it.confirm}</span>
                  ) : it.code ? (
                    <span className="min-w-0 flex-1 truncate font-mono text-caption text-ink-2 group-aria-selected:text-ink">
                      <span data-hl={`${it.id}|l`}>{it.label}</span>
                    </span>
                  ) : (
                    <span className="shrink-0 truncate text-ink-2 group-aria-selected:text-ink">
                      <span data-hl={`${it.id}|l`}>{it.label}</span>
                    </span>
                  )}
                  {it.hint && it.code ? (
                    <span
                      title={it.hint}
                      className="h-5 max-w-[40%] shrink-0 truncate rounded-chip bg-selected px-1.5 font-mono text-micro leading-5 text-ink-3 [direction:rtl]"
                    >
                      <span data-hl={`${it.id}|h`}>{it.hint}</span>
                    </span>
                  ) : it.hint ? (
                    <span className="min-w-0 truncate text-caption text-ink-3">
                      <span data-hl={`${it.id}|h`}>{it.hint}</span>
                    </span>
                  ) : null}
                  <span className="ml-auto flex shrink-0 items-center gap-1">
                    {it.meta}
                    {it.keys?.map((k) => (
                      <Kbd key={k} k={k} />
                    ))}
                  </span>
                </div>
              </div>
            ))}
            {!items.length && !changingTo ? (
              <div className="flex flex-col items-center gap-1 px-4 py-10 text-center">
                <span className="text-ink-2">
                  {mode === "bases" && bases.isError
                    ? "nit couldn't read the branches"
                    : (mode === "repo" && definitions.isFetching) || (mode === "bases" && bases.isPending)
                      ? "Looking…"
                      : `No results for “${query}”`}
                </span>
                <span className="text-caption text-ink-3">
                  {mode === "bases"
                    ? bases.isError
                      ? bases.error.message
                      : ""
                    : mode === "repo"
                      ? "# finds definitions by their exact name."
                      : mode === "line"
                        ? "Type a line number after the colon."
                        : "Try part of a file name or a command."}
                </span>
              </div>
            ) : null}
          </div>

          <div className="flex h-9 shrink-0 items-center gap-4 bg-inset px-4 text-caption text-ink-3 shadow-hairline-t">
            <span className="flex items-center gap-1.5">
              <Kbd k="ArrowUp" quiet />
              <Kbd k="ArrowDown" quiet /> Move
            </span>
            <span className="flex items-center gap-1.5">
              <Kbd k="Enter" quiet /> {opened === "bases" ? "Compare" : "Open"}
            </span>
            <span className="ml-auto flex items-center gap-1">
              {(opened === "bases" ? [] : (["commands", "symbols", "repo", "line"] as const)).map((m) => (
                <span
                  key={m}
                  data-on={typedMode === m || undefined}
                  className="flex h-5 items-center gap-1 rounded-chip px-1.5 transition-colors data-on:bg-selected data-on:text-ink"
                >
                  <b className="font-mono font-medium text-ink-2">{MODES[m]?.prefix}</b>
                  {m === "repo" ? "definitions" : m === "line" ? "line" : m}
                </span>
              ))}
            </span>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
