import { useMemo } from "react";
import { ILayoutService } from "../platform/layoutService";
import { stats } from "../platform/lines";
import { IReviewService } from "../platform/reviewService";
import { useStore } from "../platform/state";
import { useService } from "../platform/useService";
import { fileOrderOf, isFileSetAside, listedOf } from "../platform/viewedService";
import { Kbd } from "../ui/Kbd";
import { Tooltip } from "../ui/Tooltip";

/**
 * Focus mode (z): the diff alone, in a column. These are what it keeps of the rest of the review:
 * a rail of the files at its left edge, and a bar of the keys that move through it.
 */

/** A file's bar is as tall as its share of the changed lines, but never too thin to click. */
const MIN_BAR_PX = 4;

/**
 * Every file the file list shows, in its order, as a bar on the left edge: grey once viewed, the
 * open one lit, orange with comments of yours. A bar opens its file.
 */
export function FocusRail() {
  const review = useService(IReviewService);
  const files = useStore((s) => s.files);
  const prefs = useStore((s) => s.prefs);
  const data = useStore((s) => s.data);
  const categories = useStore((s) => s.categories);
  const viewed = useStore((s) => s.viewed);
  const current = useStore((s) => s.current);
  // Your own comments' files, as one string: typing a comment doesn't draw the rail again.
  const drafted = useStore((s) =>
    s.drafts
      .filter((d) => !d.proposal)
      .map((d) => d.path)
      .join("\n"),
  );
  const bars = useMemo(() => {
    const s = { files, prefs, data, categories, viewed };
    const commented = new Set(drafted.split("\n"));
    return fileOrderOf(s)
      .filter((i) => !isFileSetAside(files[i].name, s))
      .map((i) => {
        const { add, del } = stats(files[i]);
        return { index: i, name: files[i].name, add, del, commented: commented.has(files[i].name) };
      });
  }, [files, prefs, data, categories, viewed, drafted]);
  return (
    <nav
      aria-label="Files"
      className="flex w-10 shrink-0 flex-col gap-[3px] overflow-y-auto bg-canvas px-1 py-3 shadow-hairline-r"
    >
      {bars.map((b) => {
        const open = b.index === current;
        const tone = open
          ? "bg-accent"
          : b.commented
            ? "bg-orange/70"
            : viewed.has(b.name)
              ? "bg-ink-3/45"
              : "bg-line-strong";
        return (
          <Tooltip key={b.name} label={`${b.name} · +${b.add} −${b.del}`} side="right">
            <button
              type="button"
              aria-label={b.name}
              aria-current={open || undefined}
              onClick={() => review.openFile(b.index)}
              className="group/bar flex w-full shrink-0 justify-center rounded-chip"
              style={{ flexGrow: Math.max(1, b.add + b.del), flexBasis: 0, minHeight: MIN_BAR_PX }}
            >
              <span
                className={`rounded-full transition-[width,opacity] group-hover/bar:opacity-80 ${tone} ${open ? "w-2" : "w-1 group-hover/bar:w-1.5"}`}
              />
            </button>
          </Tooltip>
        );
      })}
    </nav>
  );
}

const HINTS: [string, string][] = [
  ["n", "change"],
  ["j", "file"],
  ["c", "comment"],
  ["v", "viewed, next"],
];

/** Where you are, the keys that move you on, and how much of the review is viewed. */
export function FocusBar() {
  const layout = useService(ILayoutService);
  const files = useStore((s) => s.files);
  const prefs = useStore((s) => s.prefs);
  const data = useStore((s) => s.data);
  const categories = useStore((s) => s.categories);
  const viewed = useStore((s) => s.viewed);
  const current = useStore((s) => s.current);
  const done = useStore((s) => listedOf(s).viewed);
  // Among the files the rail shows: a hidden one isn't a step j takes. Worked out when the list
  // changes, not on each move.
  const from = { files, prefs, data, categories, viewed };
  const order = fileOrderOf(from).filter((i) => !isFileSetAside(files[i].name, from));
  const position = String(order.indexOf(current) + 1);
  const shown = order.length;
  return (
    <footer className="flex h-8 shrink-0 items-center gap-4 px-4 text-caption text-ink-3 shadow-hairline-t">
      <span className="tabular-nums">
        File <span className="text-ink-2">{position === "0" ? "–" : position}</span> of {shown}
      </span>
      <span className="flex min-w-0 items-center gap-3 overflow-hidden @max-2xl/pane:hidden">
        {HINTS.map(([k, what]) => (
          <span key={k} className="flex shrink-0 items-center gap-1.5 whitespace-nowrap">
            <Kbd k={k} quiet />
            {what}
          </span>
        ))}
      </span>
      <span className="ml-auto flex shrink-0 items-center gap-2 tabular-nums">
        <span>
          <span className="text-ink-2">{done}</span> of {files.length} viewed
        </span>
        <span aria-hidden="true" className="h-1 w-16 overflow-hidden rounded-full bg-line">
          <span
            className="block h-full origin-left rounded-full bg-ink-2"
            style={{ transform: `scaleX(${files.length ? done / files.length : 0})` }}
          />
        </span>
      </span>
      <button
        type="button"
        onClick={() => layout.setFocusMode(false)}
        className="flex h-6 shrink-0 items-center gap-1.5 rounded-control px-1.5 text-ink-2 transition-colors hover:bg-hover hover:text-ink"
      >
        Leave focus
        <Kbd k="z" quiet />
      </button>
    </footer>
  );
}
