import { Menu } from "@base-ui/react/menu";
import { useState } from "react";
import { AgentDesk } from "../../ai/AgentDesk";
import { CoReviewStatus } from "../../ai/CoReviewCard";
import { useProGate } from "../../ai/ProChip";
import { useOnPullRequest } from "../../conversation/Comments";
import { PullRequestButton } from "../../conversation/PullRequest";
import { usePendingCount } from "../../conversation/ReviewSubmit";
import { openSheet } from "../../conversation/sheets";
import { IJobService } from "../../platform/jobService";
import { DEFAULT_WIDTHS, ILayoutService, isFilesPanelShown } from "../../platform/layoutService";
import { isAiLockedIn } from "../../platform/licenseService";
import { stats } from "../../platform/lines";
import { IPreferencesService } from "../../platform/preferencesService";
import { setState, useStore } from "../../platform/state";
import type { Prefs } from "../../platform/types";
import { useService } from "../../platform/useService";
import { IViewedService, listedOf } from "../../platform/viewedService";
import { SettingsButton } from "../../settings/SettingsEntry";
import { UpdateBadge } from "../../settings/UpdateBadge";
import { EXPLAINED_OFF, usePending } from "../../ui/Button";
import { IconButton } from "../../ui/IconButton";
import {
  ArrowsInLineVertical,
  ArrowsOutLineVertical,
  ChatLines,
  Check,
  EyeClosed,
  NumberedListLeft,
  Refresh,
  Search,
  SidebarCollapse,
  SidebarExpand,
  Sparks,
} from "../../ui/icons";
import { Kbd } from "../../ui/Kbd";
import { MENU_ITEM, POPUP } from "../../ui/Menu";
import { Resizer } from "../../ui/Resizer";
import { Spinner } from "../../ui/Spinner";
import { Tooltip } from "../../ui/Tooltip";
import { RatingButton } from "../RatingView";
import { BaseButton } from "./BaseButton";
import { ChangedTree } from "./ChangedTree";
import { GuideList } from "./Guide";
import { HomeLink } from "./HomeLink";
import { MergeChip } from "./MergeChip";
import { tree } from "./treeHandles";

const HIDE: { pref: keyof Prefs; label: string; category?: string }[] = [
  { pref: "hideGenerated", label: "Generated files", category: "generated" },
  { pref: "hideTests", label: "Tests", category: "test" },
  { pref: "hideDocs", label: "Docs", category: "docs" },
  { pref: "hideWhitespace", label: "Whitespace changes", category: "formatting" },
  { pref: "hideViewed", label: "Viewed files" },
];

/** Closes every folder of the tree, then opens them all again. */
function FoldButton() {
  const [closed, setClosed] = useState(false);
  return (
    <IconButton
      label={closed ? "Expand all folders" : "Collapse all folders"}
      onClick={() => {
        tree.fold?.(closed);
        setClosed(!closed);
      }}
    >
      {closed ? <ArrowsOutLineVertical /> : <ArrowsInLineVertical />}
    </IconButton>
  );
}

/** Claude's reading order: asks for one, then switches between it and the tree. */
function GuideButton() {
  const jobs = useService(IJobService);
  const preferences = useService(IPreferencesService);
  const has = useStore((s) => !!s.data?.guide);
  const on = useStore((s) => s.prefs.guided && !!s.data?.guide);
  const busy = useStore((s) => s.job?.state === "running" || s.agent?.state === "running");
  const ordering = useStore((s) => s.job?.state === "running" && s.job.kind === "guide");
  // Community: the button stays, says it is Pro's, and opens nit Pro in Settings.
  const locked = useStore(isAiLockedIn);
  const gate = useProGate();
  // The request shows here while it is on its way; the job it starts shows in the list's foot.
  const [asking, ask] = usePending(() => gate(() => jobs.guide()));
  const label = ordering
    ? "AI is ordering the files"
    : has
      ? on
        ? "Show the files as a tree"
        : "Show the suggested reading order"
      : busy
        ? "AI is working on this review. Ask for a reading order when it's done."
        : locked
          ? "Ask AI for a reading order · nit Pro"
          : "Ask AI for a reading order";
  const again = busy
    ? "AI is working on this review. Make the order again when it's done."
    : "Make the reading order again";
  const off = !has && busy;
  return (
    <>
      {/* An order kept from before puts files changed in since at its end: this asks for a new one. */}
      {on && !ordering ? (
        <Tooltip label={again}>
          <button
            type="button"
            aria-disabled={busy || undefined}
            aria-busy={asking || undefined}
            onClick={busy ? undefined : ask}
            aria-label={again}
            className={`flex h-5 items-center rounded-chip px-1 transition-colors ${
              busy ? EXPLAINED_OFF : "hover:bg-hover hover:text-ink-2"
            }`}
          >
            {asking ? <Spinner /> : <Refresh width={14} height={14} />}
          </button>
        </Tooltip>
      ) : null}
      <Tooltip label={label}>
        <button
          type="button"
          aria-disabled={off || undefined}
          aria-busy={asking || undefined}
          aria-pressed={has ? on : undefined}
          onClick={off ? undefined : has ? () => preferences.updatePreferences({ guided: !on }) : ask}
          aria-label={label}
          className={`flex h-5 items-center gap-1 rounded-chip px-1 transition-colors aria-pressed:bg-accent-tint aria-pressed:text-accent-ink ${
            off ? EXPLAINED_OFF : "hover:bg-hover hover:text-ink-2"
          }`}
        >
          {ordering || asking ? (
            <Spinner />
          ) : has ? (
            // An order to switch to; before there is one, the button asks the AI for it.
            <NumberedListLeft width={14} height={14} />
          ) : (
            <Sparks width={14} height={14} />
          )}
        </button>
      </Tooltip>
    </>
  );
}

/**
 * Sets aside what isn't the change itself: lockfiles, generated code, snapshots (as
 * .gitattributes or convention says), tests, docs, and the files you've already viewed.
 */
function HideMenu({ hidden }: { hidden: number }) {
  const preferences = useService(IPreferencesService);
  const prefs = useStore((s) => s.prefs);
  const categories = useStore((s) => s.categories);
  // The same files the progress counts: viewed marks on paths no longer in the change aren't.
  const viewed = useStore((s) => listedOf(s).viewed);
  const count = (c?: string) => (c ? Object.values(categories).filter((x) => x === c).length : viewed);
  return (
    <Menu.Root>
      <Tooltip label={hidden ? `Hide files: ${hidden} hidden` : "Hide files"}>
        <Menu.Trigger
          className={`flex h-5 items-center gap-1 rounded-chip px-1 tabular-nums transition-colors hover:bg-hover hover:text-ink-2 data-popup-open:bg-selected ${hidden ? "text-ink-2" : ""}`}
          aria-label={hidden ? `Hide files, ${hidden} hidden` : "Hide files"}
        >
          <EyeClosed width={14} height={14} />
          {hidden || null}
        </Menu.Trigger>
      </Tooltip>
      <Menu.Portal>
        <Menu.Positioner className="z-50 outline-none" sideOffset={4} align="start">
          <Menu.Popup className={`${POPUP} min-w-[210px] p-1`}>
            <div className="px-2 pt-1 pb-1.5 text-caption text-ink-3">Hide</div>
            {HIDE.map((h) => (
              <Menu.CheckboxItem
                key={h.pref}
                checked={!!prefs[h.pref]}
                onCheckedChange={(on) => preferences.updatePreferences({ [h.pref]: on })}
                closeOnClick={false}
                className={MENU_ITEM}
              >
                <span className="flex size-4 shrink-0 items-center justify-center text-accent-ink">
                  <Menu.CheckboxItemIndicator>
                    <Check width={14} height={14} />
                  </Menu.CheckboxItemIndicator>
                </span>
                <span className="flex-1">{h.label}</span>
                <span className="text-caption text-ink-3 tabular-nums">{count(h.category)}</span>
              </Menu.CheckboxItem>
            ))}
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}

const count = (n: number) => n.toLocaleString();
// Five digits and up read as 41.4K: the header has room for the size, not the digits.
const short = (n: number) =>
  n < 10_000 ? count(n) : n.toLocaleString(undefined, { notation: "compact", maximumFractionDigits: 1 });

/**
 * Hides or shows the file tree (⌘\), the Outline's toggle mirrored: at the start of the tree's
 * header while it's open, and at the start of the code header while it's closed.
 */
export function FilesToggle() {
  const layout = useService(ILayoutService);
  const open = useStore(isFilesPanelShown);
  return (
    <>
      <IconButton
        label={open ? "Hide file list" : "Show file list"}
        keys={"Mod+\\"}
        onClick={() => layout.showPanel("files")}
      >
        {open ? <SidebarCollapse /> : <SidebarExpand />}
      </IconButton>
      {/* It sits at the open list's foot. */}
      {open ? null : <UpdateBadge />}
    </>
  );
}

export function FileList() {
  const viewed = useService(IViewedService);
  const layout = useService(ILayoutService);
  const agentRunning = useStore((s) => s.agent?.state === "running" || s.job?.state === "running");
  const jobKind = useStore((s) => (s.job?.state === "running" ? s.job.kind : null));
  const agentCount = useStore((s) => s.agent?.drafts.length ?? 0);
  const width = useStore((s) => s.widths.files);
  const files = useStore((s) => s.files);
  // Of every file in the change, set aside or not, as the Hide menu counts them.
  const done = useStore((s) => listedOf(s).viewed);
  const changed = useStore((s) => listedOf(s).changed);
  const onPr = useOnPullRequest();
  const pending = usePendingCount();
  // What AI proposed isn't yours until you accept it: the co-review beside this counts those.
  const mine = useStore((s) => s.drafts.filter((d) => !d.proposal).length);
  // The co-review's mark and the update's badge share the foot: with one there, the words need a
  // wider list to fit.
  const badged = useStore((s) => !!(s.update || s.updating || s.updateFailed));
  const crowded = useStore((s) => !!s.data?.coreview) || badged;
  const asks = useStore((s) => s.asks.length);
  const branch = useStore((s) => s.data?.branch);
  const categories = useStore((s) => s.categories);
  const guided = useStore((s) => s.prefs.guided && !!s.data?.guide);
  const hidden = useStore((s) => listedOf(s).hidden);
  // The size of the change itself: generated files, tests and docs don't count.
  const code = files.reduce(
    (n, f) => {
      if (categories[f.name]) return n;
      const { add, del } = stats(f);
      return { add: n.add + add, del: n.del + del };
    },
    { add: 0, del: 0 },
  );

  return (
    <aside
      className="relative flex min-h-0 max-w-[30vw] shrink-0 flex-col bg-canvas shadow-hairline-r max-[1099px]:max-w-[calc(100vw-48px)]"
      style={{ width }}
    >
      <Resizer
        edge="right"
        label="Resize the file tree"
        value={width}
        min={200}
        max={layout.getMaxPanelWidth("files")}
        onChange={(px) => layout.setPanelWidth("files", px)}
        onReset={() => layout.setPanelWidth("files", DEFAULT_WIDTHS.files)}
      />
      <header className="@container/head group/head flex h-12 shrink-0 items-center gap-2 px-3">
        <HomeLink />
        <FilesToggle />
        <div className="flex min-w-0 flex-1 items-baseline gap-1.5">
          <span className="truncate text-body font-medium text-ink" title={branch}>
            {branch}
          </span>
          <BaseButton />
        </div>
        <PullRequestButton />
      </header>

      {/* Where the review stands: viewed of total and the size of the change, then the level and its risks. */}
      <div className="@container/stats flex shrink-0 flex-col gap-2 px-3 pb-2">
        <div className="flex h-5 items-center gap-2 pl-0.5 text-caption text-ink-3">
          <Tooltip label={`${count(done)} of ${count(files.length)} changed files viewed, the hidden ones too`}>
            <span className="shrink-0 whitespace-nowrap tabular-nums">
              <span className={done ? "text-ink" : "text-ink-2"}>{count(done)}</span> of {count(files.length)}
              {" viewed"}
            </span>
          </Tooltip>
          <MergeChip />
          <span className="ml-auto flex shrink-0 items-center gap-0.5">
            {guided ? null : <FoldButton />}
            <HideMenu hidden={hidden} />
            <GuideButton />
          </span>
        </div>
        {/* The words above say the count; the bar is how far along that is at a glance. */}
        <div className="flex h-5 items-center gap-2.5 pl-0.5">
          <div aria-hidden="true" className="h-1 min-w-0 flex-1 overflow-hidden rounded-full bg-line">
            <div
              className="h-full origin-left rounded-full bg-ink-2 transition-transform duration-200"
              style={{ transform: `scaleX(${files.length ? done / files.length : 0})` }}
            />
          </div>
          {changed ? (
            <Tooltip label={`${changed} ${changed === 1 ? "file" : "files"} you marked viewed changed since. Open`}>
              <button
                type="button"
                onClick={() => viewed.openNextChanged()}
                className="flex h-5 shrink-0 items-center rounded-chip bg-orange-tint px-1.5 text-micro font-medium text-orange-ink tabular-nums transition active:scale-97"
              >
                {changed} changed
              </button>
            </Tooltip>
          ) : null}
          <Tooltip
            label={`${count(code.add)} lines added, ${count(code.del)} removed, not counting generated files, tests and docs`}
          >
            <span className="shrink-0 font-mono text-micro tabular-nums">
              <span className="text-green">+{short(code.add)}</span>{" "}
              <span className="text-red">−{short(code.del)}</span>
            </span>
          </Tooltip>
        </div>
        <RatingButton wide />
      </div>

      {guided ? <GuideList /> : <ChangedTree />}

      {/* A narrow list keeps the counts and drops their words. */}
      <footer className="@container/foot flex h-12 shrink-0 items-center gap-1 px-2 whitespace-nowrap shadow-hairline-t">
        {agentRunning ? (
          <button
            type="button"
            onClick={() => setState({ agentOpen: true })}
            className="flex h-7 min-w-0 items-center gap-2 rounded-control px-2 text-body text-ink-2 transition-colors hover:bg-hover hover:text-ink"
          >
            <Spinner />
            <span className="truncate">
              {jobKind === "review"
                ? "AI is reviewing…"
                : jobKind === "ask"
                  ? "AI is answering…"
                  : jobKind === "guide"
                    ? "AI is ordering the files…"
                    : jobKind === "learn"
                      ? "AI is reading past reviews…"
                      : `AI is applying ${agentCount} ${agentCount === 1 ? "comment" : "comments"}…`}
            </span>
          </button>
        ) : (
          <Tooltip
            label={onPr ? "Your pending comments, summary and verdict" : "Every comment in this review"}
            keys="Mod+Shift+Enter"
            side="top"
          >
            <button
              type="button"
              onClick={() => openSheet("review")}
              className="flex h-7 items-center gap-1.5 rounded-control px-2 text-body text-ink-2 transition-colors hover:bg-hover hover:text-ink"
            >
              <ChatLines className={(onPr ? pending : mine) ? "text-orange" : ""} />
              {onPr ? (
                <>
                  {/* The list is 272px until you drag it (256 inside its padding): alone, the words fit there. */}
                  <span className={crowded ? "@max-[19.5rem]/foot:hidden" : "@max-[15.5rem]/foot:hidden"}>
                    Submit review
                  </span>
                  <span className={crowded ? "hidden @max-[19.5rem]/foot:inline" : "hidden @max-[15.5rem]/foot:inline"}>
                    Review
                  </span>
                  {pending ? (
                    <span className="flex h-4 min-w-4 items-center justify-center rounded-full bg-orange-tint px-1 text-micro font-medium text-orange-ink tabular-nums">
                      {pending}
                    </span>
                  ) : null}
                </>
              ) : (
                <span className="tabular-nums">
                  {mine}{" "}
                  <span className={crowded ? "@max-[17.5rem]/foot:hidden" : ""}>
                    {mine === 1 ? "comment" : "comments"}
                  </span>
                </span>
              )}
            </button>
          </Tooltip>
        )}
        {agentRunning || onPr ? null : <AgentDesk />}
        {agentRunning ? null : <CoReviewStatus />}
        {asks ? (
          <button
            type="button"
            onClick={() => setState({ reviewOpen: true, reviewAt: "questions" })}
            title="Your questions (only you see these)"
            className="flex h-7 items-center gap-1.5 rounded-control px-2 text-body text-ink-2 tabular-nums transition-colors hover:bg-hover hover:text-ink"
          >
            <Sparks width={14} height={14} className="text-accent-ink" />
            {asks}
          </button>
        ) : null}
        <span className="ml-auto flex items-center gap-1">
          <UpdateBadge />
          <SettingsButton />
          {/* The key is in the tooltip too: a narrow list gives its room to the badge. */}
          <span className={badged ? "flex @max-[22rem]/foot:hidden" : "flex"}>
            <Kbd k="Mod+k" quiet />
          </span>
          <IconButton
            label="Search files and commands"
            keys="Mod+k"
            side="top"
            onClick={() => setState({ palette: "all" })}
          >
            <Search />
          </IconButton>
        </span>
      </footer>
    </aside>
  );
}
