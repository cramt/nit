import { useHotkeys } from "@tanstack/react-hotkeys";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import icon from "../assets/icon.svg";
import { openDocs } from "../docs/links";
import { api, type RecentReview, type WaitingPullRequest } from "../platform/api";
import { baseLabel } from "../platform/bases";
import { ILoginOfferService } from "../platform/loginOfferService";
import { INotificationService } from "../platform/notificationService";
import { aboutQuery, launchpadQuery, waitingQuery } from "../platform/query";
import type { Rating } from "../platform/types";
import { IUpdateService } from "../platform/updateService";
import { useService } from "../platform/useService";
import { ConnectionBar } from "../review/ConnectionBar";
import { Level } from "../review/RatingView";
import { riskChip, riskLine } from "../review/rating";
import { UpdateBadge } from "../settings/UpdateBadge";
import { useUpdateProgress } from "../settings/useUpdateProgress";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";
import { IconButton } from "../ui/IconButton";
import { Archive, Book, GitBranch, OpenNewWindow, Refresh, Search, Settings, Undo } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { Tooltip } from "../ui/Tooltip";
import { Waiting } from "../ui/Working";
import { ago, Mark, RUNNING } from "./rows";

/** `~/code/shop` for a folder under the home directory; the path as it is otherwise. */
const short = (path: string) => path.replace(/^\/(Users|home)\/[^/]+/, "~");

/** One thing the Launchpad can open: a review nit remembers, or a pull request waiting for you. */
type Entry =
  | { kind: "review"; key: string; group: string; note: string; text: string; review: RecentReview }
  | { kind: "waiting"; key: string; group: string; note: string; text: string; pr: WaitingPullRequest };

const WAITING = "Waiting for your review";
/** Once you review, GitHub drops the request: these are the ones whose code moved after that. */
const CHANGED = "Changed since your review";
/** How you last reviewed one of those, in the words of its row. */
const REVIEWED: Record<string, string> = {
  APPROVED: "you approved",
  CHANGES_REQUESTED: "you requested changes",
  COMMENTED: "you commented",
};

function entries(
  reviews: RecentReview[],
  prs: WaitingPullRequest[],
  changed: WaitingPullRequest[],
  archived: boolean,
): Entry[] {
  const listed = (group: string, of: WaitingPullRequest[]) =>
    of.map(
      (pr): Entry => ({
        kind: "waiting",
        key: pr.url,
        group,
        note: "",
        text: `${pr.title} ${pr.repo} ${pr.number} ${pr.author}`.toLowerCase(),
        pr,
      }),
    );
  const waiting = [...listed(WAITING, prs), ...listed(CHANGED, changed)];
  // What's running, then what's open in a tab, then the most recent: the order you'd reach for them.
  const rank = (r: RecentReview) => (r.running ? 0 : r.open ? 1 : 2);
  const recent = reviews
    .filter((r) => archived || !r.archived)
    .sort((a, b) => rank(a) - rank(b) || b.openedAt - a.openedAt)
    .map(
      (r): Entry => ({
        kind: "review",
        key: r.id,
        group: r.repo ?? r.folder,
        note: short(r.root),
        text: `${r.title ?? ""} ${r.branch} ${r.base} ${r.repo ?? r.folder} ${r.pr ?? ""}`.toLowerCase(),
        review: r,
      }),
    );
  // Repositories keep the order of their first (best-ranked) review.
  const order = [...new Set(recent.map((e) => e.group))];
  recent.sort((a, b) => order.indexOf(a.group) - order.indexOf(b.group));
  return [...waiting, ...recent];
}

/**
 * How much a review's change asks of you, when nit has read it: its first risk, coloured, then
 * the level. A pull request nit hasn't opened yet has none to show.
 */
function RowRating({ rating }: { rating: Rating | null | undefined }) {
  if (!rating) return null;
  const [risk] = rating.risks;
  return (
    <>
      {risk ? (
        <Tooltip label={riskLine(risk)}>
          <span className="flex h-5 shrink-0 items-center rounded-chip bg-orange-tint px-1.5 text-micro font-medium text-orange-ink tabular-nums">
            {riskChip(risk)}
          </span>
        </Tooltip>
      ) : null}
      <span className="w-16 shrink-0">
        <Level rating={rating} />
      </span>
    </>
  );
}

/** One line a row: the title, then what else there is to say, quieter. */
const ROW =
  "group flex h-9 w-full items-center gap-3 rounded-control px-2.5 text-left outline-none transition-colors hover:bg-hover data-[active=true]:bg-selected";

function ReviewRow({
  r,
  active,
  onHover,
  onArchive,
}: {
  r: RecentReview;
  active: boolean;
  onHover: () => void;
  onArchive: () => void;
}) {
  const label = r.archived ? "Bring back" : "Archive";
  return (
    <div className="group/row relative">
      <a href={`/r/${r.id}/`} data-active={active} data-row onMouseMove={onHover} onFocus={onHover} className={ROW}>
        <Mark pr={!!r.pr} live={r.open} />
        <span className="flex min-w-0 flex-1 items-baseline gap-2">
          <span className={`min-w-0 truncate text-body ${r.archived ? "text-ink-2" : "text-ink"}`}>
            {r.title ?? r.branch}
          </span>
          {r.pr ? <span className="shrink-0 text-body text-ink-3 tabular-nums">#{r.pr}</span> : null}
          <span className="min-w-0 flex-1 truncate font-mono text-caption text-ink-3">
            {/* Without a pull request the branch is the title, so only where it goes is left to say. */}
            {r.title ? `${r.branch} ` : ""}
            <span className="text-line-strong">→</span> {baseLabel(r.base)}
          </span>
        </span>
        {r.running ? <Waiting className="shrink-0 text-caption">{RUNNING[r.running]}</Waiting> : null}
        {r.drafts ? (
          <span className="flex h-5 shrink-0 items-center rounded-chip bg-orange-tint px-1.5 text-micro font-medium text-orange-ink tabular-nums">
            {r.drafts} unposted
          </span>
        ) : null}
        <RowRating rating={r.rating} />
        {/* The time gives way to the archive button on the row you're on. */}
        <span
          className={`w-7 shrink-0 text-right text-caption text-ink-3 tabular-nums group-hover/row:invisible ${active ? "invisible" : ""}`}
        >
          {ago(r.openedAt)}
        </span>
      </a>
      <Tooltip label={label} keys="e">
        <button
          type="button"
          aria-label={label}
          onClick={onArchive}
          className={`absolute inset-y-0 right-1.5 my-auto flex size-7 items-center justify-center rounded-control text-ink-3 transition-colors hover:bg-hover hover:text-ink group-hover/row:visible ${active ? "visible" : "invisible"}`}
        >
          {r.archived ? <Undo width={16} height={16} /> : <Archive width={16} height={16} />}
        </button>
      </Tooltip>
    </div>
  );
}

function WaitingRow({
  pr,
  rating,
  active,
  opening,
  onHover,
  onOpen,
}: {
  pr: WaitingPullRequest;
  /** The rating of the review already open for it. */
  rating: Rating | null | undefined;
  active: boolean;
  opening: boolean;
  onHover: () => void;
  onOpen: () => void;
}) {
  const here = !!(pr.clone || pr.review);
  return (
    <button
      type="button"
      data-active={active}
      data-row
      data-opening={opening || undefined}
      onMouseMove={onHover}
      onFocus={onHover}
      onClick={onOpen}
      className={ROW}
    >
      <Mark pr live={!!pr.review} />
      <span className="flex min-w-0 flex-1 items-baseline gap-2">
        <span className="min-w-0 truncate text-body text-ink">{pr.title}</span>
        <span className="shrink-0 text-body text-ink-3 tabular-nums">#{pr.number}</span>
        <span className="min-w-0 flex-1 truncate text-caption text-ink-3">
          {pr.repo} · {pr.author}
          {pr.draft ? " · draft" : ""}
          {pr.yourReview ? ` · ${REVIEWED[pr.yourReview] ?? "you reviewed"}` : ""}
        </span>
      </span>
      <RowRating rating={rating} />
      <span
        className={`flex shrink-0 items-center gap-1 text-caption ${active ? "text-ink-2" : "text-ink-3"}`}
        title={here ? undefined : "nit hasn't reviewed in a clone of this repository yet"}
      >
        {opening ? (
          "Opening…"
        ) : here ? (
          "Review"
        ) : (
          <>
            GitHub <OpenNewWindow width={12} height={12} />
          </>
        )}
      </span>
    </button>
  );
}

function Group({ title, note, count, children }: { title: string; note: string; count: number; children: ReactNode }) {
  return (
    <section className="mt-7 first:mt-0">
      <div className="mb-1.5 flex items-baseline gap-2 px-2.5">
        <h2 className="shrink-0 text-caption font-medium text-ink-2">{title}</h2>
        {note ? <span className="min-w-0 truncate font-mono text-caption text-ink-3">{note}</span> : null}
        <span className="ml-auto shrink-0 text-caption text-ink-3 tabular-nums">{count}</span>
      </div>
      <div className="flex flex-col gap-px rounded-card bg-surface p-1 shadow-raised">{children}</div>
    </section>
  );
}

/** nit's home: the pull requests waiting for you, then every review nit remembers, by repository. */
export function Launchpad() {
  const notifications = useService(INotificationService);
  const reviews = useQuery(launchpadQuery);
  const waiting = useQuery(waitingQuery);
  // A review hears of a newer nit on its live connection; this page has none, so it asks.
  const about = useQuery(aboutQuery).data;
  const updates = useService(IUpdateService);
  useUpdateProgress();
  useEffect(() => {
    if (about) updates.applyStatus(about);
  }, [about, updates]);
  const loginOffer = useService(ILoginOfferService);
  useEffect(() => {
    if (about) void loginOffer.offer(about);
  }, [about, loginOffer]);
  const [filter, setFilter] = useState("");
  // The row you are on, by what it is: the list is read again while you look at it, and a pull
  // request that arrives above must not put another under your Enter.
  const [activeKey, setActiveKey] = useState<string | null>(null);
  // The row last shown active, so one that leaves the list (archived) hands its place to the next.
  const [lastAt, setLastAt] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const [opening, setOpening] = useState<string | null>(null);
  const [showArchived, setShowArchived] = useState(false);
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);

  const all = entries(
    reviews.data?.reviews ?? [],
    waiting.data?.pullRequests ?? [],
    waiting.data?.changed ?? [],
    showArchived,
  );
  const archivedCount = reviews.data?.reviews.filter((r) => r.archived).length ?? 0;
  const ratings = new Map(reviews.data?.reviews.map((r) => [r.id, r.rating]));

  /** Everything on the page, asked for now: the reviews, GitHub (past the answer nit keeps) and nit's own version. */
  const refresh = async () => {
    if (refreshing) return;
    setRefreshing(true);
    const ask = async () => {
      await queryClient.cancelQueries({ queryKey: waitingQuery.queryKey });
      const [found] = await Promise.all([
        api.waiting(true),
        queryClient.refetchQueries({ queryKey: launchpadQuery.queryKey }),
        queryClient.refetchQueries({ queryKey: aboutQuery.queryKey }),
      ]);
      queryClient.setQueryData(waitingQuery.queryKey, found);
      for (const { host, why } of found.failed ?? []) notifications.error(`${host} didn't answer: ${why}`);
      const [out] = found.signedOut ?? [];
      if (out)
        notifications.notify(`Not signed in to ${out}`, {
          label: "Sign in",
          run: () => void navigate({ to: "/settings", search: { page: "connections" } }),
        });
    };
    await ask()
      .catch((err) => notifications.error((err as Error).message))
      .finally(() => setRefreshing(false));
  };
  const setArchived = async (r: RecentReview, archived: boolean) => {
    try {
      await api.archiveReview(r.id, archived);
    } catch (err) {
      notifications.error((err as Error).message);
      return;
    }
    await queryClient.invalidateQueries({ queryKey: ["launchpad"] });
    if (archived) notifications.info(`Archived ${r.title ?? r.branch}`, () => void setArchived(r, false));
  };
  const archive = (e: Entry | undefined) =>
    e?.kind === "review" ? void setArchived(e.review, !e.review.archived) : undefined;
  const shown = useMemo(() => {
    const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
    return words.length ? all.filter((e) => words.every((w) => e.text.includes(w))) : all;
  }, [all, filter]);
  const found = shown.findIndex((e) => e.key === activeKey);
  // One that left the list (archived) leaves its place to the next.
  const at = found !== -1 ? found : activeKey === null ? 0 : Math.min(lastAt, Math.max(0, shown.length - 1));
  if (at !== lastAt) setLastAt(at);
  const setActive = (index: number) => setActiveKey(shown[index]?.key ?? null);

  // One at a time: the slower would take you away from the one you got. Meanwhile the list says
  // which one is opening and the others don't take a click.
  const open = async (e: Entry | undefined) => {
    if (!e || opening) return;
    if (e.kind === "review") return void location.assign(`/r/${e.review.id}/`);
    const { pr } = e;
    if (pr.review) return void location.assign(`/r/${pr.review}/`);
    if (!pr.clone) return void window.open(pr.url, "_blank", "noreferrer");
    setOpening(pr.url);
    try {
      const { id } = await api.openReview(pr.clone, String(pr.number));
      location.assign(`/r/${id}/`);
    } catch (err) {
      setOpening(null);
      notifications.error((err as Error).message);
    }
  };

  // The keyboard drives the list from anywhere on the page; typing goes to the filter, and the
  // arrows, Enter and Esc work from inside it too.
  const move = (to: number) => {
    const n = shown.length;
    if (!n) return;
    const next = (to + n) % n;
    setActive(next);
    list.current?.querySelectorAll<HTMLElement>("[data-row]")[next]?.scrollIntoView({ block: "nearest" });
  };
  const inFilter = { ignoreInputs: false } as const;
  useHotkeys([
    { hotkey: "ArrowDown", callback: () => move(at + 1), options: inFilter },
    { hotkey: "ArrowUp", callback: () => move(at - 1), options: inFilter },
    { hotkey: "J", callback: () => move(at + 1) },
    { hotkey: "K", callback: () => move(at - 1) },
    {
      hotkey: "Enter",
      // On a button or a row with the focus, Enter is its own.
      callback: (e) => {
        if (document.activeElement?.closest("a, button")) return;
        e.preventDefault();
        void open(shown[at]);
      },
      options: { ...inFilter, preventDefault: false },
    },
    { hotkey: "Mod+Z", callback: () => notifications.undoLast() },
    { hotkey: "R", callback: () => void refresh() },
    { hotkey: "E", callback: () => archive(shown[at]) },
    { hotkey: "/", callback: () => input.current?.focus() },
    { hotkey: "Mod+,", callback: () => void navigate({ to: "/settings" }), options: inFilter },
    { hotkey: "F1", callback: () => openDocs(), options: inFilter },
    {
      hotkey: "Escape",
      callback: () => {
        setFilter("");
        input.current?.blur();
      },
      options: { ...inFilter, target: input },
    },
  ]);

  if (reviews.isError)
    return (
      <EmptyState
        icon={<GitBranch />}
        title="nit can't list your reviews"
        body={reviews.error.message}
        actions={
          <Button tone="primary" onClick={() => reviews.refetch()}>
            Try again
          </Button>
        }
      />
    );

  const groups: { title: string; note: string; rows: { e: Entry; index: number }[] }[] = [];
  shown.forEach((e, index) => {
    const last = groups.at(-1);
    if (last?.title === e.group) {
      last.rows.push({ e, index });
      // One folder is worth naming; reviews from several worktrees of a repository have no one folder.
      if (last.note !== e.note) last.note = "";
    } else groups.push({ title: e.group, note: e.note, rows: [{ e, index }] });
  });
  const failed = waiting.data?.failed ?? [];
  const read = waiting.dataUpdatedAt && !failed.length ? ago(waiting.dataUpdatedAt) : null;
  const empty = reviews.data && !all.length && !archivedCount && !waiting.isPending;

  return (
    <main className="flex h-full flex-col bg-page">
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-[720px] px-4 pt-12 pb-16">
          <header className="flex items-center gap-3 px-2.5">
            <img src={icon} alt="" width={40} height={40} className="size-10 shrink-0 rounded-card shadow-raised" />
            <div className="min-w-0">
              <h1 className="flex items-baseline gap-2 text-display font-semibold text-ink">
                nit
                <span className="text-caption font-normal tracking-normal text-ink-3 tabular-nums">
                  {reviews.data?.version}
                </span>
              </h1>
              <p className="truncate text-body text-ink-3">Keyboard-first code review, on your machine</p>
            </div>
            <ConnectionBar />
            <span className="ml-auto flex shrink-0 items-center gap-3">
              {waiting.isPending || refreshing ? (
                <span className="text-caption text-ink-3">Asking GitHub…</span>
              ) : failed.length ? (
                <Tooltip label={failed.map((f) => `${f.host}: ${f.why}`).join("\n")}>
                  <span className="text-caption text-orange-ink">GitHub didn't answer</span>
                </Tooltip>
              ) : null}
              <UpdateBadge />
              <span className="flex items-center gap-1">
                <IconButton
                  label={read ? `Refresh · read ${read === "now" ? "just now" : `${read} ago`}` : "Refresh"}
                  keys="r"
                  loading={refreshing}
                  onClick={() => void refresh()}
                >
                  <Refresh />
                </IconButton>
                <IconButton label="Docs" keys="F1" onClick={() => openDocs()}>
                  <Book />
                </IconButton>
                <IconButton label="Settings" keys="Mod+," onClick={() => void navigate({ to: "/settings" })}>
                  <Settings />
                </IconButton>
              </span>
            </span>
          </header>

          {empty ? null : (
            <label className="mt-6 flex h-9 items-center gap-2.5 rounded-card bg-surface px-3 shadow-raised transition focus-within:shadow-focus-card">
              <Search width={16} height={16} className="shrink-0 text-ink-3" />
              <input
                ref={input}
                value={filter}
                onChange={(e) => {
                  setFilter(e.target.value);
                  setActiveKey(null);
                }}
                placeholder="Filter reviews"
                aria-label="Filter reviews"
                spellCheck={false}
                className="h-full min-w-0 flex-1 bg-transparent text-reading text-ink outline-none placeholder:text-ink-3"
              />
              {filter ? null : <Kbd k="/" quiet />}
            </label>
          )}

          <div
            ref={list}
            inert={!!opening}
            aria-busy={!!opening || undefined}
            className={`mt-7 ${opening ? "[&_[data-row]:not([data-opening])]:opacity-45" : ""}`}
          >
            {groups.map((g) => (
              <Group key={g.title} title={g.title} note={g.note} count={g.rows.length}>
                {g.rows.map(({ e, index }) =>
                  e.kind === "review" ? (
                    <ReviewRow
                      key={e.key}
                      r={e.review}
                      active={index === at}
                      onHover={() => setActive(index)}
                      onArchive={() => archive(e)}
                    />
                  ) : (
                    <WaitingRow
                      key={e.key}
                      pr={e.pr}
                      rating={e.pr.review ? ratings.get(e.pr.review) : null}
                      active={index === at}
                      opening={opening === e.pr.url}
                      onHover={() => setActive(index)}
                      onOpen={() => void open(e)}
                    />
                  ),
                )}
              </Group>
            ))}
            {archivedCount ? (
              <button
                type="button"
                onClick={() => setShowArchived((on) => !on)}
                className="mx-auto mt-6 flex h-7 items-center gap-1.5 rounded-control px-2.5 text-caption text-ink-3 transition-colors hover:bg-hover hover:text-ink-2"
              >
                <Archive width={14} height={14} />
                {showArchived ? "Hide archived" : `Show ${archivedCount} archived`}
              </button>
            ) : null}
            {all.length && !shown.length ? (
              <p className="px-2.5 py-10 text-center text-body text-ink-3">Nothing matches “{filter}”.</p>
            ) : null}
          </div>

          {empty ? (
            <div className="mt-20 flex flex-col items-center text-center">
              <img src={icon} alt="" width={56} height={56} className="size-14 rounded-window shadow-raised" />
              <p className="mt-4 text-reading font-medium text-ink">No reviews yet</p>
              <p className="mt-1 text-body text-ink-3">Start one from a repository on a branch with changes.</p>
              <code className="mt-4 rounded-control bg-surface px-3 py-1.5 font-mono text-body text-ink-2 shadow-raised">
                cd your-repo && nit
              </code>
            </div>
          ) : null}
        </div>
      </div>
      {empty ? null : (
        <footer
          data-key-hints
          className="flex h-9 shrink-0 items-center justify-center gap-5 text-caption text-ink-3 shadow-hairline-t"
        >
          <span className="flex items-center gap-1.5">
            <Kbd k="ArrowUp" quiet />
            <Kbd k="ArrowDown" quiet /> Move
          </span>
          <span className="flex items-center gap-1.5">
            <Kbd k="Enter" quiet /> Open
          </span>
          <span className="flex items-center gap-1.5">
            <Kbd k="e" quiet /> Archive
          </span>
          <span className="flex items-center gap-1.5">
            <Kbd k="/" quiet /> Filter
          </span>
          <span className="flex items-center gap-1.5">
            <Kbd k="r" quiet /> Refresh
          </span>
        </footer>
      )}
    </main>
  );
}
