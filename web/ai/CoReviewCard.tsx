import { type ReactNode, useState } from "react";
import { isWaiting } from "../platform/draftsService";
import { IJobService } from "../platform/jobService";
import { INavigationService } from "../platform/navigationService";
import { getState, setState, useStore } from "../platform/state";
import { type CoReview, LENSES } from "../platform/types";
import { useService } from "../platform/useService";
import { Chip } from "../ui/Chip";
import { IconButton } from "../ui/IconButton";
import { ArrowUpRight, Sparks } from "../ui/icons";
import { basename } from "../ui/paths";
import { Tooltip } from "../ui/Tooltip";
import { Note } from "./AgentPanel";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** "just now", "4 min ago", "2 h ago", else the date. */
export function ago(at: number) {
  const min = Math.round((Date.now() - at) / 60_000);
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  if (min < 24 * 60) return `${Math.round(min / 60)} h ago`;
  return new Date(at).toLocaleDateString();
}

/** What the card leads with: what waits for you, else that it is all answered; an empty review is a result, not silence. */
export function headline(r: CoReview, waiting = r.found) {
  if (waiting) return `${plural(waiting, "finding")} to answer`;
  return r.found ? "All findings answered" : "Covered, nothing to raise";
}

/** One line under it: how much of the change was read, and since when. */
export function readLine(r: CoReview) {
  const since = r.since ? ` changed since ${r.since.slice(0, 7)}` : "";
  return `Read ${r.covered.length} of ${plural(r.files, "file")}${since}`;
}

const DOT = {
  checked: "bg-green",
  cleared: "bg-ink-3",
  unchecked: "bg-orange",
  parted: "bg-red",
  finding: "bg-accent-solid",
} as const;

/** The focus it was asked for, when it had one. */
export function LensChip({ report }: { report: CoReview }) {
  const lens = LENSES.find((l) => l.id === report.lens && l.id !== "general");
  return lens ? <Chip tone="accent">{lens.label}</Chip> : null;
}

/**
 * One row: a dot for what kind of line it is, a place, and the line itself, on one line. A click
 * opens the whole of it in place, and keyboard focus wraps it too; the arrow opens the file.
 * `whole` is for where there is room to read: the line is all there, and the row itself goes to
 * its place in the code.
 */
export function Row({
  dot,
  place,
  label,
  line,
  onOpen,
  action,
  whole = false,
}: {
  dot: keyof typeof DOT;
  place?: string;
  /** What kind of line it is, in words: not a place in the code. */
  label?: string;
  line: ReactNode;
  onOpen?: () => void;
  /** One more thing to do with what the row names, at its end. */
  action?: ReactNode;
  whole?: boolean;
}) {
  const [full, setFull] = useState(false);
  const said = (
    <>
      {label ? <span className="mr-1.5 font-medium text-ink">{label}</span> : null}
      {place ? <span className="mr-1.5 font-mono text-caption text-ink">{place}</span> : null}
      <span className="text-ink-2">{line}</span>
    </>
  );
  if (whole)
    return (
      <div
        className={`flex w-full min-w-0 items-start gap-2 rounded-chip px-2 text-caption leading-5 transition-colors ${onOpen ? "hover:bg-hover focus-within:bg-hover" : ""}`}
      >
        <span aria-hidden className={`mt-[9px] size-1.5 shrink-0 rounded-full ${DOT[dot]}`} />
        {onOpen ? (
          <button type="button" onClick={onOpen} className="min-w-0 flex-1 py-0.5 text-left outline-none">
            {said}
          </button>
        ) : (
          <p className="min-w-0 flex-1 py-0.5">{said}</p>
        )}
      </div>
    );
  return (
    <div className="group/row flex w-full min-w-0 items-start gap-2 rounded-chip px-2 text-caption leading-5 transition-colors hover:bg-hover focus-within:bg-hover">
      <span aria-hidden className={`mt-[9px] size-1.5 shrink-0 rounded-full ${DOT[dot]}`} />
      <button
        type="button"
        aria-expanded={full}
        onClick={() => setFull((f) => !f)}
        className={`min-w-0 flex-1 py-0.5 text-left outline-none focus-visible:whitespace-normal ${full ? "whitespace-normal" : "truncate"}`}
      >
        {said}
      </button>
      {onOpen ? (
        <IconButton
          label="Open in the code"
          size="sm"
          onClick={onOpen}
          className="opacity-0 group-hover/row:opacity-100 group-focus-within/row:opacity-100"
        >
          <ArrowUpRight width={12} height={12} />
        </IconButton>
      ) : null}
      {action}
    </div>
  );
}

export function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-2">
      <h4 className="px-2 pb-0.5 text-micro font-medium text-ink-3">{title}</h4>
      {children}
    </section>
  );
}

/** What the review names that reads as a file: no spaces, and an extension. */
const looksLikeFile = (path: string) => /^\S+\.[A-Za-z0-9]+$/.test(path);

/**
 * Opens a place the review names: a changed file in the diff, any other file of the repository on
 * its own (what it followed beyond the diff is read there). Nothing for what isn't a file.
 */
export function useOpen() {
  const navigation = useService(INavigationService);
  return (path: string | null, line?: number | null) => {
    if (!path) return undefined;
    const changed = getState().files.some((f) => f.name === path);
    if (!changed && !looksLikeFile(path)) return undefined;
    return () => {
      setState({ agentOpen: false });
      // A place named without a line (or with one that didn't parse) opens at the file's top.
      navigation.openLocation({ path, line: typeof line === "number" && Number.isFinite(line) ? line : 1 });
    };
  };
}

/**
 * What a co-review covered, as a compact card: the files it read and what it followed, what it
 * let go and why, what no test covers, and what it still couldn't check. Every path in it was checked against the diff.
 */
export function CoReviewCard({
  report: r,
  bare = false,
}: {
  report: CoReview;
  /** Its summary is already said above it. */
  bare?: boolean;
}) {
  const open = useOpen();
  const couldnt = r.unchecked.length + (r.unread.length ? 1 : 0);
  const untested = r.untested ?? [];
  // A report saved before nit read the change's structure has none.
  const { structure } = r;
  return (
    <div className="min-w-0">
      {r.summary && !bare ? (
        <p className="px-2 pb-1 text-body leading-snug text-ink-2">
          <Note text={r.summary} />
        </p>
      ) : null}
      {structure ? (
        <Group title="Structure">
          <Row dot="checked" line={<Note text={structure.said} />} />
          {structure.notes.map((n) => (
            <Row
              key={`${n.path}:${n.line}:${n.note}`}
              dot="cleared"
              place={n.path ? `${basename(n.path)}${n.line ? `:${n.line}` : ""}` : undefined}
              line={<Note text={n.note} />}
              onOpen={open(n.path, n.line)}
            />
          ))}
        </Group>
      ) : null}
      {r.covered.length || r.traced.length ? (
        <Group title="Checked">
          {r.covered.map((c) => (
            <Row
              key={c.path}
              dot="checked"
              place={basename(c.path)}
              line={<Note text={c.note} />}
              onOpen={open(c.path)}
            />
          ))}
          {r.traced.map((t) => (
            <Row
              key={t.what}
              dot="checked"
              line={<Note text={t.what} />}
              onOpen={open(t.evidence[0]?.split(":")[0] ?? null, Number(t.evidence[0]?.split(":")[1]?.split("-")[0]))}
            />
          ))}
        </Group>
      ) : null}
      {r.resolved.length ? (
        <Group title="Resolved by the new commits">
          {r.resolved.map((x) => (
            <Row
              key={`${x.path}:${x.line}:${x.body}`}
              dot="checked"
              place={`${basename(x.path)}:${x.line}`}
              line={<Note text={x.body} />}
              onOpen={open(x.path, x.line)}
            />
          ))}
        </Group>
      ) : null}
      {r.cleared.length ? (
        <Group title="Looked into, and fine">
          {r.cleared.map((c) => (
            <Row
              key={`${c.path}:${c.line}:${c.concern}`}
              dot="cleared"
              place={`${basename(c.path)}${c.line ? `:${c.line}` : ""}`}
              line={
                <>
                  <Note text={c.concern} />
                  <span className="text-ink-3"> · </span>
                  <Note text={c.why} />
                </>
              }
              onOpen={open(c.path, c.line)}
            />
          ))}
        </Group>
      ) : null}
      {untested.length ? (
        <Group title="Tests">
          {untested.map((u) => (
            <Row
              key={`${u.path}:${u.what}`}
              dot="unchecked"
              place={u.path ? basename(u.path) : undefined}
              line={<Note text={u.what} />}
              onOpen={open(u.path)}
            />
          ))}
        </Group>
      ) : null}
      {couldnt ? (
        <Group title="Couldn't check">
          {r.unchecked.map((u) => (
            <Row
              key={`${u.path}:${u.what}`}
              dot="unchecked"
              place={u.path ? basename(u.path) : undefined}
              line={<Note text={u.what} />}
              onOpen={open(u.path)}
            />
          ))}
          {r.unread.length ? (
            <Row
              dot="unchecked"
              line={`Didn't say it read ${r.unread.map(basename).join(", ")}`}
              onOpen={open(r.unread[0] ?? null)}
            />
          ) : null}
        </Group>
      ) : null}
      {r.dropped.length ? (
        <details className="mx-2 mt-2 text-caption text-ink-3">
          <summary className="cursor-pointer">{plural(r.dropped.length, "finding")} dropped by nit's checks</summary>
          <ul className="mt-1 space-y-1">
            {r.dropped.map((d) => (
              <li key={d.body} className="leading-snug">
                <span className="text-ink-2">{d.reason}:</span> {d.body}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      <p className="mt-2 truncate px-2 text-micro text-ink-3">
        {r.guidelines.inline.length || r.guidelines.indexed
          ? `Guidelines from the base branch: ${r.guidelines.inline.length} in full${r.guidelines.indexed ? `, ${r.guidelines.indexed} more on request` : ""}`
          : "No project guidelines"}
      </p>
    </div>
  );
}

/**
 * The last co-review, at the foot of the file list: a mark and what waits on you, or how much it
 * read. A click goes to it: the next finding to answer, in the code, or the AI panel once none waits.
 */
export function CoReviewStatus() {
  const report = useStore((s) => s.data?.coreview ?? null);
  const waiting = useStore((s) => s.drafts.filter(isWaiting).length);
  const jobs = useService(IJobService);
  if (!report) return null;
  return (
    <Tooltip
      label={waiting ? "Go to the next finding" : `What the co-review read, ${ago(report.at)}`}
      keys="g a"
      side="top"
    >
      <button
        type="button"
        aria-label={`Co-review: ${headline(report, waiting).toLowerCase()}. ${readLine(report)}`}
        onClick={() => jobs.openCoReview()}
        className="flex h-7 items-center gap-1.5 rounded-control px-2 text-body text-ink-2 tabular-nums transition-colors hover:bg-hover hover:text-ink"
      >
        <Sparks width={14} height={14} className={waiting ? "text-accent-ink" : "text-green"} />
        {/* What waits on you, in words; with nothing waiting, how much it read. */}
        {waiting ? (
          <span>
            {waiting} <span className="@max-[23rem]/foot:hidden">to answer</span>
          </span>
        ) : (
          <span>
            <span className="@max-[23rem]/foot:hidden">Read </span>
            {report.covered.length}/{report.files}
          </span>
        )}
      </button>
    </Tooltip>
  );
}
