import { splitLabel } from "../conversation/review";
import { IDraftsService, isWaiting } from "../platform/draftsService";
import { useStore, useStoreList } from "../platform/state";
import { useService } from "../platform/useService";
import { Note } from "./AgentPanel";
import { Group, Row, useOpen } from "./CoReviewCard";

/** A finding in a few words: its first sentence, without its label. The rest is on its card, a click away. */
function titleOf(body: string) {
  const text = splitLabel(body).rest.trim().split("\n")[0] ?? "";
  return /^.*?[.!?](?=\s|$)/.exec(text)?.[0] ?? text;
}

/**
 * What the last co-review said about one file: the findings that wait and the ones you dismissed,
 * what it read the file for, what it looked into and let go, what it followed from here, and what
 * it couldn't check. Null when it said nothing of this file.
 */
export function useFileCoReview(path: string | undefined) {
  const report = useStore((s) => s.data?.coreview ?? null);
  const proposed = useStoreList((s) => s.drafts.filter((d) => d.proposal && d.path === path)).toSorted(
    (a, b) => a.start - b.start,
  );
  if (!report || !path) return null;
  const said = {
    waiting: proposed.filter(isWaiting),
    dismissed: proposed.filter((d) => d.proposal?.dismissed),
    read: report.covered.find((c) => c.path === path),
    cleared: report.cleared.filter((c) => c.path === path),
    built: (report.structure?.notes ?? []).filter((n) => n.path === path),
    followed: report.traced.filter((t) => t.evidence.some((e) => e.split(":")[0] === path)),
    unchecked: report.unchecked.filter((u) => u.path === path),
    untested: (report.untested ?? []).filter((u) => u.path === path),
    unread: report.unread.includes(path),
  };
  const any =
    said.read ||
    said.unread ||
    proposed.length ||
    said.cleared.length ||
    said.built.length ||
    said.followed.length ||
    said.unchecked.length ||
    said.untested.length;
  return any ? said : null;
}

export type FileCoReviewSaid = NonNullable<ReturnType<typeof useFileCoReview>>;

/**
 * The co-review of the file you are on, in the panel beside the code, on a tab of its own next to
 * the outline: it has the panel's whole height, so every line is there in full, under a heading
 * for what it is. A line that names a place goes to it in the code.
 */
export function FileCoReview({ said }: { said: FileCoReviewSaid }) {
  const draftsService = useService(IDraftsService);
  const open = useOpen();
  const { waiting, dismissed, read, cleared, built, followed, unchecked, untested, unread } = said;
  return (
    <section aria-label="Co-review of this file" className="min-h-0 flex-1 overflow-y-auto px-1 pb-3">
      {waiting.length ? (
        <Group title="To answer">
          {waiting.map((d) => (
            <Row
              key={d.id}
              whole
              dot={d.proposal?.severity === "important" ? "parted" : "finding"}
              place={d.start ? `${d.end}` : undefined}
              line={<Note text={titleOf(d.body)} />}
              onOpen={() => draftsService.focusDraft(d.id)}
            />
          ))}
        </Group>
      ) : null}
      {unread || unchecked.length ? (
        <Group title="Not checked">
          {unread ? <Row whole dot="unchecked" line="AI didn't say it read this file" /> : null}
          {unchecked.map((u) => (
            <Row key={u.what} whole dot="unchecked" line={<Note text={u.what} />} />
          ))}
        </Group>
      ) : null}
      {untested.length ? (
        <Group title="Tests">
          {untested.map((u) => (
            <Row key={u.what} whole dot="unchecked" line={<Note text={u.what} />} />
          ))}
        </Group>
      ) : null}
      {read?.note || followed.length ? (
        <Group title="Covered">
          {read?.note ? <Row whole dot="checked" line={<Note text={read.note} />} /> : null}
          {followed.map((t) => (
            <Row
              key={t.what}
              whole
              dot="checked"
              line={<Note text={t.what} />}
              onOpen={open(t.evidence[0]?.split(":")[0] ?? null, Number(t.evidence[0]?.split(":")[1]?.split("-")[0]))}
            />
          ))}
        </Group>
      ) : null}
      {cleared.length ? (
        <Group title="Looked into, and fine">
          {cleared.map((c) => (
            <Row
              key={`${c.line}:${c.concern}`}
              whole
              dot="cleared"
              place={c.line ? `${c.line}` : undefined}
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
      {built.length ? (
        <Group title="How it is built">
          {built.map((n) => (
            <Row
              key={`${n.line}:${n.note}`}
              whole
              dot="cleared"
              place={n.line ? `${n.line}` : undefined}
              line={<Note text={n.note} />}
              onOpen={open(n.path, n.line)}
            />
          ))}
        </Group>
      ) : null}
      {dismissed.length ? (
        <Group title="Dismissed">
          {dismissed.map((d) => (
            <Row
              key={d.id}
              whole
              dot="cleared"
              place={d.start ? `${d.end}` : undefined}
              line={<Note text={titleOf(d.body)} />}
              onOpen={() => draftsService.focusDraft(d.id)}
            />
          ))}
        </Group>
      ) : null}
    </section>
  );
}
