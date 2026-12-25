import { useState } from "react";
import { isWaiting } from "../platform/draftsService";
import { useStore } from "../platform/state";
import { NavArrowRight, Sparks } from "../ui/icons";
import { Note } from "./AgentPanel";
import { ago, CoReviewCard, headline, readLine } from "./CoReviewCard";

/**
 * The last co-review in a line, where a review is written and where the pull request is read:
 * what it made of the change in a sentence, how much it read, and what still waits for you. A
 * click opens the rest in place. Nothing when there was no co-review.
 */
export function CoReviewLine() {
  const report = useStore((s) => s.data?.coreview ?? null);
  const waiting = useStore((s) => s.drafts.filter(isWaiting).length);
  const [open, setOpen] = useState(false);
  if (!report) return null;
  return (
    <section className="rounded-card ring ring-line">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="group/line flex w-full items-start gap-2.5 rounded-card px-3 py-2.5 text-left outline-none focus-visible:shadow-focus-field"
      >
        <Sparks width={14} height={14} className="mt-[3px] shrink-0 text-accent-ink" aria-hidden />
        <span className="min-w-0 flex-1">
          <span className={`block text-body text-ink ${open ? "" : "line-clamp-2"}`}>
            {report.summary ? <Note text={report.summary} /> : headline(report, waiting)}
          </span>
          <span className="mt-0.5 block text-caption text-ink-3 tabular-nums">
            {waiting ? <span className="text-accent-ink">{waiting} to answer · </span> : null}
            {readLine(report)} · {ago(report.at)}
          </span>
        </span>
        <NavArrowRight
          width={12}
          height={12}
          className={`mt-1 shrink-0 text-ink-3 transition-transform group-hover/line:text-ink-2 ${open ? "rotate-90" : ""}`}
        />
      </button>
      {open ? (
        <div className="px-1.5 pb-2">
          <CoReviewCard report={report} bare />
        </div>
      ) : null}
    </section>
  );
}
