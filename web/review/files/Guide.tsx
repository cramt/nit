import type { FileDiffMetadata } from "@pierre/diffs";
import { newsPaths } from "../../platform/agentNews";
import { draftCountsOf } from "../../platform/draftsService";
import { stats } from "../../platform/lines";
import { IReviewService } from "../../platform/reviewService";
import { useStore } from "../../platform/state";
import { useService, useServices } from "../../platform/useService";
import { listedOf } from "../../platform/viewedService";
import { RightClick } from "../../ui/Menu";
import { ChangedMark, fileMenu, ViewedMark } from "./ChangedTree";

const LETTER: Record<FileDiffMetadata["type"], { text: string; ink: string }> = {
  new: { text: "A", ink: "text-green" },
  deleted: { text: "D", ink: "text-red" },
  change: { text: "M", ink: "text-orange" },
  "rename-pure": { text: "R", ink: "text-accent-ink" },
  "rename-changed": { text: "R", ink: "text-accent-ink" },
};

function Row({ index }: { index: number }) {
  const review = useService(IReviewService);
  const file = useStore((s) => s.files[index]);
  const current = useStore((s) => s.current === index);
  const viewed = useStore((s) => s.viewed.has(file.name));
  const changed = useStore((s) => s.changedSinceViewed.has(file.name));
  const drafts = useStore((s) => draftCountsOf(s.drafts).get(file.name) ?? 0);
  const news = useStore((s) => newsPaths(s).includes(file.name));
  const { add, del } = stats(file);
  const slash = file.name.lastIndexOf("/");
  const letter = LETTER[file.type];
  return (
    <button
      type="button"
      onPointerEnter={() => review.prepareFile(file.name)}
      onClick={() => review.openFile(index)}
      aria-current={current ? "true" : undefined}
      data-path={file.name}
      title={viewed ? `${file.name} · Viewed` : changed ? `${file.name} · Changed since you viewed it` : file.name}
      className="flex h-7 w-full items-center gap-2 rounded-control pr-2 pl-6 text-left text-body text-ink-2 transition-colors hover:bg-hover aria-current:bg-selected aria-current:text-ink"
    >
      <span className="min-w-0 flex-1 truncate">
        <span className={viewed ? "text-ink-3" : ""}>{file.name.slice(slash + 1)}</span>
        {slash > 0 ? <span className="ml-1.5 text-caption text-ink-3">{file.name.slice(0, slash)}</span> : null}
      </span>
      {news ? <span title="Your agent changed it" className="size-1.75 shrink-0 rounded-full bg-accent" /> : null}
      {viewed ? (
        <ViewedMark />
      ) : changed ? (
        <ChangedMark />
      ) : (
        <span className="shrink-0 text-caption tabular-nums">
          {drafts ? <span className="mr-1.5 text-orange">{drafts}</span> : null}
          {add ? <span className="text-green">+{add}</span> : null}
          {add && del ? " " : null}
          {del ? <span className="text-red">−{del}</span> : null}
        </span>
      )}
      <span className={`w-2.5 shrink-0 text-center font-mono text-micro ${letter.ink}`}>{letter.text}</span>
    </button>
  );
}

/**
 * The files in the order Claude suggests reading them: chapters of a few files that belong
 * together, the heart of the change first. j / k walk it in this order.
 */
export function GuideList() {
  const guide = useStore((s) => s.data?.guide);
  const files = useStore((s) => s.files);
  // Hidden files (generated, tests…) stay out, as in the tree.
  const shownNames = useStore((s) => listedOf(s).shown);
  const shown = new Set(shownNames);
  const at = new Map(files.map((f, i) => [f.name, i]));
  const chapters = (guide ?? [])
    .map((c) => ({ ...c, rows: c.files.filter((n) => shown.has(n)).flatMap((n) => at.get(n) ?? []) }))
    .filter((c) => c.rows.length);
  const services = useServices();
  return (
    <RightClick
      resolve={(target) => {
        const path = target.closest<HTMLElement>("[data-path]")?.dataset.path;
        return path ? fileMenu(path, services) : null;
      }}
      className="flex min-h-0 flex-1 flex-col"
    >
      <nav aria-label="Files in reading order" className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-2">
        {chapters.map((c, n) => (
          <section key={c.title} className="pt-2">
            <h3 className="flex items-baseline gap-2 px-2 text-caption font-medium text-ink">
              <span className="w-2.5 shrink-0 text-ink-3 tabular-nums">{n + 1}</span>
              <span className="min-w-0">{c.title}</span>
            </h3>
            <p className="mb-1 pr-2 pl-6.5 text-caption leading-4 text-ink-3">{c.why}</p>
            {c.rows.map((i) => (
              <Row key={i} index={i} />
            ))}
          </section>
        ))}
      </nav>
    </RightClick>
  );
}
