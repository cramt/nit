import { parseDiffFromFile } from "@pierre/diffs";
import { FileDiff } from "@pierre/diffs/react";
import { useDebouncedValue } from "@tanstack/react-pacer/debouncer";
import { useQuery } from "@tanstack/react-query";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { HelpLink } from "../../docs/HelpLink";
import { IActionRegistry } from "../../platform/actionRegistry";
import { api, base as reviewBase } from "../../platform/api";
import { IClipboardService } from "../../platform/clipboardService";
import { DEFAULT_WIDTHS, ILayoutService } from "../../platform/layoutService";
import { INotificationService } from "../../platform/notificationService";
import { conflictFileQuery, useConflicts } from "../../platform/query";
import { type ConflictPick, setState, useStore } from "../../platform/state";
import { useTheme } from "../../platform/themeService";
import type { ConflictFile, ConflictSide, Conflicts } from "../../platform/types";
import { useService, useServices } from "../../platform/useService";
import { UpdateBadge } from "../../settings/UpdateBadge";
import { Button } from "../../ui/Button";
import { IconButton } from "../../ui/IconButton";
import {
  ArrowLeft,
  Check,
  Copy,
  GitMerge,
  MagicWand,
  NavArrowDown,
  NavArrowUp,
  Refresh,
  Undo,
  WarningTriangle,
} from "../../ui/icons";
import { Kbd } from "../../ui/Kbd";
import { ProgressRing } from "../../ui/ProgressRing";
import { basename, dirname } from "../../ui/paths";
import { Resizer } from "../../ui/Resizer";
import { Tooltip } from "../../ui/Tooltip";
import { CodeBlock, HIGHLIGHTER, langFor } from "../Code";
import { DIFF_CSS, useCodeMetrics } from "../code-view";
import { FilePath } from "../FilePath";
import {
  abortMerge,
  canMoveConflict,
  edit,
  isRegion,
  markGenerated,
  markResolved,
  moveConflict,
  openConflicts,
  picksOf,
  regionsOf,
  resultOf,
  sidesOf,
  stage,
  startOver,
  take,
  takeFile,
  undo,
  useWriting,
} from "./session";

type Operation = NonNullable<Conflicts["operation"]>;
type Listed = Conflicts["files"][number];

const nameOf = (side: ConflictSide) => side.name || side.commit;
/** What git is doing, with the sides by name: "ours" and "theirs" swap meaning in a rebase. */
const TITLE: Record<Operation["kind"], (op: Operation) => [verb: string, what: string, onto: string]> = {
  merge: (op) => ["Merging", nameOf(op.theirs), "into"],
  rebase: (op) => ["Rebasing", nameOf(op.theirs), "onto"],
  "cherry-pick": (op) => ["Picking", op.theirs.commit, "onto"],
  revert: (op) => ["Reverting", op.theirs.commit, "on"],
};
const RULE: Record<string, string> = {
  same: "both sides made the same change",
  reformat: "one side only moved space; the other side's change is kept",
  apart: "the sides changed different tokens; both changes are applied",
  entries: "each side added or changed different entries; both are kept, by key",
};
const HOW: Record<ConflictPick["how"], (op: Operation, pick: ConflictPick) => string> = {
  rule: (_, pick) => pick.rule ?? "rule",
  ours: (op) => nameOf(op.ours),
  theirs: (op) => nameOf(op.theirs),
  "ours-theirs": () => "both",
  "theirs-ours": () => "both",
  edited: () => "edited",
};
/** Each side in plain words. Git's own names mislead: in a rebase "ours" is not your work. */
const SIDE = { ours: "Current", theirs: "Incoming" };
const ABOUT: Record<Operation["kind"], { ours: string; theirs: string }> = {
  merge: { ours: "the branch you are on", theirs: "the branch being merged in" },
  rebase: { ours: "the branch you are rebasing onto", theirs: "the commit being replayed onto it" },
  "cherry-pick": { ours: "the branch you are on", theirs: "the commit being picked" },
  revert: { ours: "the branch you are on", theirs: "the file before the reverted commit" },
};
const about = (op: Operation, side: "ours" | "theirs") =>
  `${SIDE[side]}: ${ABOUT[op.kind][side]}. Git calls it "${side}".`;
const MARKER = /^(<<<<<<<|=======|>>>>>>>|\|\|\|\|\|\|\|)( |$)/m;
const TINT = { ours: "bg-accent-tint text-accent-ink", theirs: "bg-orange-tint text-orange-ink" };
// Numbered code laid out as Pierre lays out a diff, so the result sits under the two sides.
const CODE = "font-mono [&_.line::before]:mr-[14px] [&_.line::before]:w-[23px]";
const lineCount = (text: string) => text.split("\n").length - (text.endsWith("\n") || !text ? 1 : 0);
/** The diff's own text size and line height, for code drawn beside it. */
function useCodeStyle() {
  const fontSize = useStore((s) => s.prefs.fontSize);
  const { lineHeight } = useCodeMetrics();
  return { fontSize, lineHeight: `${lineHeight}px` };
}
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/**
 * A merge, rebase, cherry-pick or revert that stopped on conflicts, in the review's own three
 * columns: the files in conflict, one conflict with each side as its diff against the base and
 * the result under them, and the file's conflicts. Nothing is written until a file is marked
 * resolved; nit never commits or continues.
 */
export function ConflictsPane() {
  const notifications = useService(INotificationService);
  const conflicts = useConflicts();
  const path = useStore((s) => s.conflict.path);
  const narrow = useStore((s) => s.narrow);
  const op = conflicts?.operation ?? null;
  const files = conflicts?.files ?? [];
  const current = files.find((f) => f.path === path);

  // The operation ended (finished or aborted in the terminal): nothing left to show here.
  const was = useRef<string | null>(null);
  useEffect(() => {
    if (op) was.current = op.kind;
    else if (conflicts && was.current) {
      notifications.notify(`The ${was.current} ended, so the conflict view closed.`);
      setState({ view: "review" });
    }
  }, [op, conflicts, notifications]);
  // The file in focus left the list (resolved outside nit): move to one that is there.
  useEffect(() => {
    if (files.length && !files.some((f) => f.path === path)) openConflicts();
  }, [files, path]);

  if (!op) return <main className="min-w-0 flex-1 bg-page" />;
  return (
    <>
      {narrow ? null : <Files op={op} files={files} path={path} />}
      {current?.resolved ? (
        <Resolved
          file={current}
          finish={files.every((f) => f.resolved) ? `git ${op.kind} --continue` : null}
          toMake={files.filter((f) => f.made === "stale" || f.made === "unstaged").length}
        />
      ) : current ? (
        <FileView key={current.path} path={current.path} op={op} narrow={narrow} />
      ) : (
        <main className="min-w-0 flex-1 bg-page" />
      )}
    </>
  );
}

/** The left column, in the file list's place: what git is doing, and every path it left unmerged. */
function Files({ op, files, path }: { op: Operation; files: Listed[]; path: string | null }) {
  const layout = useService(ILayoutService);
  const notifications = useService(INotificationService);
  const clipboard = useService(IClipboardService);
  const width = useStore((s) => s.widths.files);
  // What a tool writes is set aside: its own group, and no part of the count of what to resolve.
  const own = files.filter((f) => !f.generated);
  const generated = files.filter((f) => f.generated);
  const done = own.filter((f) => f.resolved).length;
  const stale = generated.filter((f) => f.made === "stale" || f.made === "unstaged").length;
  const [verb, what, onto] = TITLE[op.kind](op);
  const finish = `git ${op.kind} --continue`;
  // Aborting drops every resolution made so far: the first press asks, the second does it.
  const [aborting, setAborting] = useState(false);
  // Returned, so the button shows the abort under way.
  const abort = () => {
    if (!aborting) return setAborting(true);
    return abortMerge().catch((error) => {
      setAborting(false);
      notifications.error(error instanceof Error ? error.message : "Couldn't abort the merge.");
    });
  };
  return (
    <aside
      className="relative flex min-h-0 max-w-[30vw] shrink-0 flex-col bg-canvas shadow-hairline-r"
      style={{ width }}
      aria-label="Files in conflict"
    >
      <Resizer
        edge="right"
        label="Resize the file list"
        value={width}
        min={200}
        max={layout.getMaxPanelWidth("files")}
        onChange={(px) => layout.setPanelWidth("files", px)}
        onReset={() => layout.setPanelWidth("files", DEFAULT_WIDTHS.files)}
      />
      <header className="@container/head flex h-12 shrink-0 items-center gap-2 px-3">
        <IconButton label="Back to the review" keys="Esc" onClick={() => setState({ view: "review" })}>
          <ArrowLeft />
        </IconButton>
        <div
          className="flex min-w-0 flex-1 items-baseline gap-1.5"
          title={`${verb} ${what} ${onto} ${nameOf(op.ours)}`}
        >
          <span className="shrink-0 text-body font-medium text-ink">{verb}</span>
          <span className="truncate font-mono text-caption text-ink-2">{what}</span>
          {/* What comes in names the merge. Where it goes is the branch you're on, which the Current chip
              names too, so a list short of room drops it. */}
          <span className="shrink-0 text-caption text-ink-3 @max-[17rem]/head:hidden">{onto}</span>
          <span className="truncate font-mono text-caption text-ink-2 @max-[17rem]/head:hidden">{nameOf(op.ours)}</span>
        </div>
      </header>
      <div className="flex h-7 shrink-0 items-center gap-2.5 pr-2 pl-3.5 text-caption text-ink-3">
        <Tooltip label={`${done} of ${own.length} files resolved, not counting generated files`}>
          <span className="flex shrink-0 items-center gap-1.5 whitespace-nowrap tabular-nums">
            <ProgressRing value={own.length ? done / own.length : 1} />
            <span>
              <span className={done ? "text-ink" : "text-ink-2"}>{done}</span> of {own.length}
            </span>
          </span>
        </Tooltip>
        <span className="truncate">resolved</span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto px-1.5 py-1">
        {own.map((f) => (
          <FileRow key={f.path} file={f} current={f.path === path} />
        ))}
        {generated.length ? <div className="px-2 pt-3 pb-1 text-caption font-medium text-ink-3">Generated</div> : null}
        {generated.map((f) => (
          <FileRow key={f.path} file={f} current={f.path === path} />
        ))}
      </div>
      {/* nit stops at staged: the commit is yours, so the command to finish is here to copy. */}
      <footer className="flex h-12 shrink-0 items-center gap-1 px-3 shadow-hairline-t">
        {files.every((f) => f.resolved) ? (
          <>
            {stale ? (
              <Tooltip
                label={`${stale} generated ${stale === 1 ? "file is" : "files are"} still to be made again: run the command that makes ${stale === 1 ? "it" : "them"} before you finish`}
              >
                <span className="flex h-5 shrink-0 items-center gap-1 rounded-chip bg-orange-tint px-1.5 text-micro font-medium text-orange-ink tabular-nums">
                  <Refresh width={12} height={12} />
                  {stale}
                </span>
              </Tooltip>
            ) : null}
            <span className="min-w-0 flex-1 truncate font-mono text-caption text-ink-2">{finish}</span>
            <IconButton
              label="Copy the command that finishes it"
              side="top"
              onClick={() => clipboard.copy(finish, "Command")}
            >
              <Copy />
            </IconButton>
          </>
        ) : (
          <span className="min-w-0 flex-1 text-caption leading-tight text-ink-3">
            Marking a file resolved stages it
          </span>
        )}
        {op.kind === "merge" ? (
          <Tooltip label="End the merge and put the checkout back as it was before it" side="top">
            <Button
              tone="ghost"
              size="sm"
              className={aborting ? "shrink-0 text-red-ink hover:text-red-ink" : "shrink-0"}
              onClick={abort}
              onBlur={() => setAborting(false)}
            >
              {aborting ? "Abort the merge?" : "Abort"}
            </Button>
          </Tooltip>
        ) : null}
      </footer>
    </aside>
  );
}

function FileRow({ file, current }: { file: Listed; current: boolean }) {
  const notifications = useService(INotificationService);
  const picked = useStore((s) => s.conflict.picks[file.path]?.filter(Boolean).length ?? 0);
  const open = file.regions == null ? null : file.regions - picked;
  return (
    <div
      aria-current={current || undefined}
      className="group flex h-7 items-center gap-1.5 rounded-control pr-1.5 pl-2 transition-colors hover:bg-hover aria-current:bg-selected"
    >
      <button
        type="button"
        onClick={() => openConflicts(file.path)}
        className="flex h-full min-w-0 flex-1 items-center gap-1.5 text-left text-body"
        title={file.path}
      >
        <span className={`shrink-0 ${file.resolved ? "text-ink-3" : current ? "text-ink" : "text-ink-2"}`}>
          {basename(file.path)}
        </span>
        <span className="min-w-0 truncate text-caption text-ink-3">{dirname(file.path).replace(/\/$/, "")}</span>
      </button>
      {file.resolved ? (
        <>
          <IconButton
            label="Put back in conflict, as it was"
            className="size-5! opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
            onClick={() => startOver(file.path).catch((e) => notifications.error(message(e)))}
          >
            <Undo width={14} height={14} />
          </IconButton>
          {file.made === "stale" || file.made === "unstaged" ? (
            <span
              className="flex shrink-0 text-orange"
              title={file.made === "stale" ? "Stale: not made again yet" : "Made again, not staged"}
            >
              <Refresh width={14} height={14} />
            </span>
          ) : (
            <Check width={14} height={14} weight="bold" className="shrink-0 text-green" />
          )}
        </>
      ) : file.generated ? (
        <span className="flex shrink-0 text-ink-3" title="A tool writes this file: take a side, then make it again">
          <Refresh width={14} height={14} />
        </span>
      ) : (
        <span
          className={`flex h-4 min-w-4 shrink-0 items-center justify-center rounded-chip px-1 font-mono text-micro font-medium tabular-nums ${open === 0 ? "bg-green-tint text-green-ink" : "bg-red-tint text-red-ink"}`}
        >
          {open === 0 ? <Check width={12} height={12} weight="bold" /> : (open ?? "!")}
        </span>
      )}
    </div>
  );
}

/** The middle column's frame: the diff pane's header, with what this file can do on the right. */
function Pane({ path, actions, children }: { path: string; actions?: ReactNode; children: ReactNode }) {
  const narrow = useStore((s) => s.narrow);
  return (
    <main className="@container/pane flex min-w-0 flex-1 flex-col bg-page">
      <header className="flex h-12 shrink-0 items-center gap-2 px-3 shadow-hairline-b @2xl/pane:gap-3 @2xl/pane:px-4">
        {narrow ? (
          <IconButton label="Back to the review" keys="Esc" onClick={() => setState({ view: "review" })}>
            <ArrowLeft />
          </IconButton>
        ) : null}
        <UpdateBadge />
        <FilePath path={path} />
        <div className="ml-auto flex shrink-0 items-center gap-1.5">
          {actions}
          <HelpLink page="merge-conflicts" label="Docs: merge conflicts" />
        </div>
      </header>
      {children}
    </main>
  );
}

/** A state of a file with no code to show, in the middle of the pane like the page's other empty states. */
function Notice(props: { icon: ReactNode; title: string; body: string; children: ReactNode }) {
  return (
    <div className="grid min-h-0 flex-1 place-items-center px-4">
      <div className="flex max-w-sm flex-col items-center text-center">
        <span className="mb-3 flex size-9 items-center justify-center rounded-control bg-inset text-ink-3 ring ring-line">
          {props.icon}
        </span>
        <p className="text-reading font-medium text-ink">{props.title}</p>
        <p className="mt-1 text-ink-3">{props.body}</p>
        <div className="mt-4 flex flex-wrap items-center justify-center gap-2">{props.children}</div>
      </div>
    </div>
  );
}

/**
 * A path nit resolved: staged, and still possible to put back while the operation lasts. A
 * generated file a side was taken of also says whether the tool has made it again.
 */
function Resolved({ file, finish, toMake }: { file: Listed; finish: string | null; toMake: number }) {
  const notifications = useService(INotificationService);
  const clipboard = useService(IClipboardService);
  const failed = (e: unknown) => notifications.error(message(e));
  const [icon, title, body] =
    file.made === "stale"
      ? [
          <Refresh key="stale" className="text-orange" />,
          "Stale until it is made again",
          "One side was taken to get on with the merge. Run the command that makes this file; it shows here once the file has changed.",
        ]
      : file.made === "unstaged"
        ? [
            <Refresh key="made" className="text-orange" />,
            "Made again, not staged",
            "The file changed since a side was taken. Stage it so the commit has what the tool wrote.",
          ]
        : finish && toMake
          ? [
              // Resolved, but a file a tool writes still has one side's copy: finishing now commits it.
              <Refresh key="wait" className="text-orange" />,
              "Resolved, but not ready to finish",
              `${toMake} generated ${toMake === 1 ? "file is" : "files are"} still to be made again. Run the command that makes ${toMake === 1 ? "it" : "them"} first.`,
            ]
          : finish
            ? [
                // The last file done: what finishes the merge is said here, not only at the list's foot.
                <Check key="all" className="text-green" />,
                "Every conflict is resolved",
                "The commit is yours. Finish in your terminal:",
              ]
            : [
                <Check key="done" />,
                "Resolved and staged",
                "It can go back to how git left it until the commit is made.",
              ];
  const settled = file.made !== "stale" && file.made !== "unstaged";
  return (
    <Pane path={file.path}>
      <Notice icon={icon} title={title} body={body}>
        {file.made === "unstaged" ? (
          <Button tone="primary" onClick={() => stage(file.path).catch(failed)}>
            <Check width={14} height={14} weight="bold" /> Stage
          </Button>
        ) : null}
        {finish && settled && !toMake ? (
          <Button tone="primary" onClick={() => clipboard.copy(finish, "Command")}>
            <Copy width={14} height={14} /> <span className="font-mono">{finish}</span>
          </Button>
        ) : null}
        <Button onClick={() => startOver(file.path).catch(failed)}>
          <Undo width={14} height={14} /> Put back in conflict
        </Button>
      </Notice>
    </Pane>
  );
}

function FileView({ path, op, narrow }: { path: string; op: Operation; narrow: boolean }) {
  const notifications = useService(INotificationService);
  const query = useQuery(conflictFileQuery(path));
  const file = query.data;
  const at = useStore((s) => s.conflict.at);
  const all = useStore((s) => s.conflict.picks);
  const canUndo = useStore((s) => s.conflict.undo.length > 0);
  const writing = useWriting(path);
  const regions = regionsOf(file);
  const picks = picksOf(file, all);
  const result = file ? resultOf(file, picks) : null;
  const failed = (e: unknown) => notifications.error(message(e));
  // Open conflicts a rule resolves: what the wand would do.
  const ready = regions.filter((r, i) => r.rule && !picks[i]).length;
  const services = useServices();
  const runAction = (id: string) =>
    services
      .get(IActionRegistry)
      .actions.find((a) => a.id === id)
      ?.run(services);
  const metrics = useCodeStyle();

  if (!file) return <Pane path={path}>{null}</Pane>;
  if (!file.chunks) return <WholeFile file={file} op={op} failed={failed} />;
  // The list and this file's conflicts come in with the renders above.
  const movable = canMoveConflict();
  const index = Math.min(at, regions.length - 1);
  const region = regions[index];
  if (!region) return <Pane path={path}>{null}</Pane>;
  const pick = picks[index] ?? null;
  // Where the conflict starts in the result as it stands: an open conflict counts as its first side.
  const chunk = file.chunks.indexOf(region);
  let line = 1;
  let n = 0;
  for (const c of file.chunks.slice(0, chunk)) line += lineCount(isRegion(c) ? (picks[n++]?.text ?? c.ours) : c.same);
  const before = file.chunks[chunk - 1];
  const after = file.chunks[chunk + 1];
  const above = before && !isRegion(before) ? before.same.split("\n").slice(-4, -1) : [];
  const below = after && !isRegion(after) ? after.same.split("\n").slice(0, 3) : [];

  return (
    <>
      <Pane
        path={path}
        actions={
          <>
            <Checks path={path} result={result} open={picks.filter((p) => !p).length} />
            <IconButton
              label={ready ? `Resolve ${ready} of the open conflicts by rule` : "No rule applies to the open conflicts"}
              keys="w"
              disabled={!ready}
              explained
              onClick={() => runAction("conflict-wand")}
              className="relative"
            >
              <MagicWand />
              {ready ? (
                <span className="absolute -top-0.5 -right-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-accent-solid px-0.5 font-mono text-micro font-medium text-on-accent">
                  {ready}
                </span>
              ) : null}
            </IconButton>
            <IconButton
              label={canUndo ? "Undo the last pick" : "Nothing to undo"}
              keys="u"
              disabled={!canUndo}
              explained
              onClick={undo}
            >
              <Undo />
            </IconButton>
            <IconButton
              label={movable ? "Previous conflict" : "This is the only conflict"}
              keys="p"
              disabled={!movable}
              explained
              onClick={() => moveConflict(-1)}
            >
              <NavArrowUp />
            </IconButton>
            <IconButton
              label={movable ? "Next conflict" : "This is the only conflict"}
              keys="n"
              disabled={!movable}
              explained
              onClick={() => moveConflict(1)}
            >
              <NavArrowDown />
            </IconButton>
            <Tooltip
              label={
                result == null
                  ? "Pick a side for every conflict first: then this writes the file and stages it"
                  : "Write the file with these picks and stage it"
              }
              keys="Mod+Enter"
            >
              <Button
                tone={result == null ? "secondary" : "primary"}
                disabled={result == null}
                explained
                loading={writing}
                onClick={() => void markResolved().catch(failed)}
              >
                <Check width={14} height={14} weight="bold" /> Mark resolved
              </Button>
            </Tooltip>
          </>
        }
      >
        <div className="min-h-0 flex-1 overflow-auto">
          {file.remade ? <Remade path={path} remade={file.remade} /> : null}
          <div className={`grid shadow-hairline-b ${narrow ? "" : "grid-cols-2"}`}>
            <Side
              side="ours"
              label={op.ours}
              about={about(op, "ours")}
              last={file.last[0]}
              path={path}
              id={`${file.seen}:${index}`}
              base={region.base}
              text={region.ours}
              baseLine={region.lines[0]}
              line={region.lines[1]}
              taken={pick?.how === "ours"}
            />
            <Side
              side="theirs"
              label={op.theirs}
              about={about(op, "theirs")}
              last={file.last[1]}
              path={path}
              id={`${file.seen}:${index}`}
              base={region.base}
              text={region.theirs}
              baseLine={region.lines[0]}
              line={region.lines[2]}
              taken={pick?.how === "theirs"}
              divided={!narrow}
            />
          </div>
          <div className="flex h-9 items-center gap-2 px-4 text-body">
            <span className="font-medium text-ink">Result</span>
            {pick ? (
              <Tooltip
                label={pick.how === "rule" ? `Rule: ${RULE[pick.rule ?? ""] ?? pick.rule}` : "How it was resolved"}
              >
                <span className="flex h-5 items-center gap-1 rounded-chip bg-field px-1.5 text-caption text-ink-2 inset-ring inset-ring-line">
                  {pick.how === "rule" ? <MagicWand width={12} height={12} /> : null}
                  {HOW[pick.how](op, pick)}
                </span>
              </Tooltip>
            ) : null}
            <span className="ml-auto flex items-center gap-1">
              <Tooltip label={`Keep both: ${nameOf(op.ours)}'s lines, then ${nameOf(op.theirs)}'s`}>
                <Button tone="ghost" onClick={() => take("ours-theirs")}>
                  Both <Kbd k="3" quiet />
                </Button>
              </Tooltip>
              <Tooltip label={`Keep both: ${nameOf(op.theirs)}'s lines, then ${nameOf(op.ours)}'s`}>
                <Button tone="ghost" onClick={() => take("theirs-ours")}>
                  {nameOf(op.theirs)} first <Kbd k="4" quiet />
                </Button>
              </Tooltip>
            </span>
          </div>
          <div className={`pb-6 ${CODE}`} style={metrics}>
            <div className="opacity-55">
              <CodeBlock source={above.join("\n")} lang={langFor(path)} startLine={line - above.length} />
            </div>
            {/* The box to type in lies over the highlighted lines and shows itself when it has focus. */}
            <div className="group relative bg-accent-tint inset-shadow-marker">
              <div className="group-focus-within:invisible">
                {pick?.text ? (
                  <CodeBlock source={pick.text.replace(/\n$/, "")} lang={langFor(path)} startLine={line} />
                ) : (
                  <p className="pl-[37px] font-sans text-body text-ink-3">
                    {pick ? "Both sides' lines are removed" : "Take a side, or press e and type the result"}
                  </p>
                )}
              </div>
              <textarea
                data-conflict-result
                aria-label="Result"
                spellCheck={false}
                value={pick?.text ?? ""}
                onChange={(e) => edit(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") e.currentTarget.blur();
                  if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void markResolved().catch(failed);
                  e.stopPropagation();
                }}
                className="absolute inset-0 size-full resize-none overflow-hidden bg-transparent pr-4 pl-[37px] whitespace-pre text-ink opacity-0 outline-none focus:opacity-100"
              />
            </div>
            <div className="opacity-55">
              <CodeBlock
                source={below.join("\n")}
                lang={langFor(path)}
                startLine={line + (pick ? lineCount(pick.text) : lineCount(region.ours))}
              />
            </div>
          </div>
        </div>
      </Pane>
      {narrow ? null : <Regions file={file} picks={picks} index={index} op={op} />}
    </>
  );
}

/**
 * Above a file nothing calls generated, whose past merges were never its two sides put
 * together: the reader says whether a tool writes it. Yes goes into the repository's own
 * `.nit/config.toml`; no is remembered in this browser.
 */
function Remade({ path, remade }: { path: string; remade: NonNullable<ConflictFile["remade"]> }) {
  const notifications = useService(INotificationService);
  const key = `nit:written-by-hand:${reviewBase}:${path}`;
  const [declined, setDeclined] = useState(() => {
    try {
      return localStorage.getItem(key) !== null;
    } catch {
      return false; // storage is blocked: ask again next time
    }
  });
  if (declined) return null;
  const no = () => {
    try {
      localStorage.setItem(key, "1");
    } catch {
      // storage is blocked: the answer lasts for this visit
    }
    setDeclined(true);
  };
  const yes = () =>
    markGenerated(path)
      .then((file) => notifications.notify(`Added to ${file}. Commit it to share.`))
      .catch((e) => notifications.error(message(e)));
  return (
    <div className="flex min-h-10 items-center gap-2 bg-orange-tint px-4 py-1 text-body text-ink shadow-hairline-b">
      <Refresh width={14} height={14} className="shrink-0 text-orange" />
      <span className="min-w-0 flex-1">
        Made by a tool? In {remade.novel} of its last {remade.merges} merges the result had lines neither side wrote.
      </span>
      <Button onClick={yes}>Set aside as generated</Button>
      <Button tone="ghost" onClick={no}>
        No
      </Button>
    </div>
  );
}

/** One side of a conflict: what it did to the base's lines, and who last changed the file there. */
function Side(props: {
  side: "ours" | "theirs";
  label: ConflictSide;
  /** Which side this is, in plain words. */
  about: string;
  last: ConflictSide | null;
  path: string;
  id: string;
  base: string;
  text: string;
  /** Where the region starts in the base, and on this side. */
  baseLine: number;
  line: number;
  taken: boolean;
  divided?: boolean;
}) {
  const { side, label, about, last, path, id, base, text, baseLine, line, taken, divided } = props;
  const { darkThemeName, lightThemeName, resolvedColorScheme } = useTheme();
  const metrics = useCodeStyle();
  const diff = useMemo(() => {
    if (base === text) return null;
    const parsed = parseDiffFromFile(
      { name: path, contents: base, cacheKey: `conflict:${id}:base` },
      { name: path, contents: text, cacheKey: `conflict:${id}:${side}` },
    );
    // Parsed as a file of its own, numbered from 1: moved to where the lines are in each version.
    const hunks = parsed.hunks.map((h) => ({
      ...h,
      deletionStart: h.deletionStart + baseLine - 1,
      additionStart: h.additionStart + line - 1,
    }));
    return { ...parsed, hunks };
  }, [base, text, path, id, side, baseLine, line]);
  const options = {
    theme: { dark: darkThemeName, light: lightThemeName },
    themeType: resolvedColorScheme,
    diffStyle: "unified" as const,
    preferredHighlighter: HIGHLIGHTER,
    diffIndicators: "bars" as const,
    lineDiffType: "word-alt" as const,
    disableFileHeader: true,
    unsafeCSS: DIFF_CSS,
  };
  return (
    <section className={`min-w-0 ${divided ? "shadow-hairline-l" : ""}`}>
      <div className="flex h-9 items-center gap-2 pr-2 pl-4 text-body">
        <Tooltip label={about}>
          <span
            className={`flex h-5 shrink-0 items-center gap-1.5 rounded-chip px-1.5 font-mono text-caption ${TINT[side]}`}
          >
            <span className="font-sans font-medium">{SIDE[side]}</span>
            {nameOf(label)}
          </span>
        </Tooltip>
        {last ? (
          <Tooltip label={`${last.commit} by ${last.author}: the last change to this file on ${nameOf(label)}`}>
            <span className="min-w-0 truncate text-ink-3">{last.subject}</span>
          </Tooltip>
        ) : null}
        <Button tone="ghost" className={`ml-auto ${taken ? "text-green!" : ""}`} onClick={() => take(side)}>
          {taken ? <Check width={14} height={14} weight="bold" /> : null}
          {taken ? "Taken" : "Take"} <Kbd k={side === "ours" ? "1" : "2"} quiet />
        </Button>
      </div>
      {diff ? (
        <FileDiff fileDiff={diff} options={options} />
      ) : (
        <div className={`pb-2 ${CODE}`} style={metrics}>
          <CodeBlock source={text.replace(/\n$/, "")} lang={langFor(path)} startLine={line} />
          <p className="px-4 pt-1 font-sans text-caption text-ink-3">
            {text ? "Unchanged here but for what both sides share" : "Removes these lines"}
          </p>
        </div>
      )}
    </section>
  );
}

/** The right column, in the outline's place: the file's conflicts, and what each was resolved to. */
function Regions(props: { file: ConflictFile; picks: (ConflictPick | null)[]; index: number; op: Operation }) {
  const { file, picks, index, op } = props;
  const layout = useService(ILayoutService);
  const width = useStore((s) => s.widths.outline);
  const regions = regionsOf(file);
  return (
    <aside
      className="@container/regions relative flex min-h-0 max-w-[30vw] shrink-0 flex-col bg-canvas shadow-hairline-l"
      style={{ width }}
      aria-label="Conflicts in this file"
    >
      <Resizer
        edge="left"
        label="Resize the conflict list"
        value={width}
        min={200}
        max={layout.getMaxPanelWidth("outline")}
        onChange={(px) => layout.setPanelWidth("outline", px)}
        onReset={() => layout.setPanelWidth("outline", DEFAULT_WIDTHS.outline)}
      />
      <header className="flex h-12 shrink-0 items-center gap-2 px-3">
        <span className="text-body font-medium text-ink">Conflicts</span>
        <span className="text-caption text-ink-3 tabular-nums">
          {picks.filter(Boolean).length} of {regions.length}
        </span>
      </header>
      <div className="min-h-0 flex-1 overflow-auto px-1.5">
        {regions.map((r, i) => {
          const pick = picks[i];
          const shown = (pick?.text || r.ours || r.theirs).split("\n").find((l) => l.trim()) ?? "";
          return (
            <button
              type="button"
              // biome-ignore lint/suspicious/noArrayIndexKey: conflicts keep their order
              key={i}
              onClick={() => setState((s) => ({ conflict: { ...s.conflict, at: i } }))}
              title={`Line ${r.lines[1]} on ${nameOf(op.ours)}, ${r.lines[2]} on ${nameOf(op.theirs)}`}
              aria-current={i === index || undefined}
              className="group flex h-7 w-full min-w-0 items-center gap-1.5 rounded-control px-2 text-left transition-colors hover:bg-hover aria-current:bg-selected"
            >
              <span
                aria-hidden
                className={`flex size-4 shrink-0 items-center justify-center rounded-chip font-mono text-micro font-medium ${pick ? "bg-green-tint text-green-ink" : "bg-red-tint text-red-ink"}`}
              >
                {pick ? <Check width={12} height={12} weight="bold" /> : i + 1}
              </span>
              <span className="min-w-0 flex-1 truncate font-mono text-caption text-ink-2 group-aria-current:text-ink">
                {shown.trim()}
              </span>
              {pick ? <span className="shrink-0 text-caption text-ink-3">{HOW[pick.how](op, pick)}</span> : null}
            </button>
          );
        })}
      </div>
      <footer className="flex h-12 shrink-0 items-center gap-2.5 px-3 text-caption text-ink-3 shadow-hairline-t">
        <span className="flex items-center gap-1">
          <Kbd k="1" quiet />
          <Kbd k="2" quiet /> side
        </span>
        <span className="flex items-center gap-1">
          <Kbd k="3" quiet /> both
        </span>
        {/* The wand above says `w` too: a narrow list lets this one go rather than cut it off. */}
        <span className="flex items-center gap-1 @max-[14rem]/regions:hidden">
          <Kbd k="w" quiet /> rules
        </span>
      </footer>
    </aside>
  );
}

/** What code can tell about the whole result, once every conflict in the file has one. */
function Checks({ path, result, open }: { path: string; result: string | null; open: number }) {
  const [text] = useDebouncedValue(result, { wait: 250 });
  const checked = useQuery({
    queryKey: ["conflict-check", path, text],
    queryFn: () => api.checkConflict(path, text ?? ""),
    enabled: text != null,
    retry: false,
    gcTime: 0,
  }).data;
  if (result == null)
    return <span className="pr-1 text-caption text-ink-3 tabular-nums @max-lg/pane:hidden">{open} left</span>;
  const wrong = [
    MARKER.test(result) ? "a conflict marker is left in the result" : "",
    checked?.syntax ? `line ${checked.syntax} does not parse` : "",
    checked?.duplicates.length ? `declared twice: ${checked.duplicates.join(", ")}` : "",
  ].filter(Boolean);
  const label = wrong.length
    ? `The result: ${wrong.join("; ")}`
    : checked
      ? "The result parses and declares nothing twice"
      : "No conflict markers left";
  return (
    <Tooltip label={label}>
      <span
        className={`flex size-7 items-center justify-center ${wrong.length ? "text-orange" : "text-green"}`}
        role="img"
        aria-label={label}
      >
        {wrong.length ? <WarningTriangle /> : <Check weight="bold" />}
      </span>
    </Tooltip>
  );
}

const KIND: Record<string, (op: Operation) => [title: string, body: string]> = {
  "deleted-by-them": (op) => [
    `Deleted on ${nameOf(op.theirs)}`,
    `${nameOf(op.ours)} changed this file and ${nameOf(op.theirs)} deleted it.`,
  ],
  "deleted-by-us": (op) => [
    `Deleted on ${nameOf(op.ours)}`,
    `${nameOf(op.theirs)} changed this file and ${nameOf(op.ours)} deleted it.`,
  ],
  "added-by-us": (op) => [
    `Only on ${nameOf(op.ours)}`,
    "The other side has this file under another name, or not at all.",
  ],
  "added-by-them": (op) => [
    `Only on ${nameOf(op.theirs)}`,
    "The other side has this file under another name, or not at all.",
  ],
  "both-deleted": () => ["Removed on both sides", "Each side renamed this file to something else."],
};

/** A path with no lines to merge: deleted on a side, binary, or too big. One side's file, or none. */
function WholeFile({ file, op, failed }: { file: ConflictFile; op: Operation; failed: (e: unknown) => void }) {
  const has = sidesOf(file);
  const run = (side: "ours" | "theirs" | "delete") => void takeFile(side).catch(failed);
  // A tool writes it: its lines are nobody's to choose between, so a side stands in until
  // the tool runs again.
  const made = file.generated && has.ours && has.theirs;
  const [title, body] = made
    ? ["Made by a tool", "Don't merge it by hand. Take one side to go on, then run the command that makes it."]
    : (KIND[file.kind]?.(op) ?? [
        "No lines to merge",
        "Both sides changed this file, and it is binary or too big to merge by lines.",
      ]);
  return (
    <Pane path={file.path}>
      <Notice icon={made ? <Refresh /> : <GitMerge />} title={title} body={body}>
        {has.ours ? (
          <Tooltip label={about(op, "ours")}>
            <Button onClick={() => run("ours")}>
              Keep {nameOf(op.ours)}'s <Kbd k="1" quiet />
            </Button>
          </Tooltip>
        ) : null}
        {has.theirs ? (
          <Tooltip label={about(op, "theirs")}>
            <Button onClick={() => run("theirs")}>
              Keep {nameOf(op.theirs)}'s <Kbd k="2" quiet />
            </Button>
          </Tooltip>
        ) : null}
        {has.ours && has.theirs ? null : (
          <Button onClick={() => run("delete")}>
            Delete the file <Kbd k="Backspace" quiet />
          </Button>
        )}
      </Notice>
    </Pane>
  );
}
