import { baseName, otherThanPullRequest, UNCOMMITTED } from "../../platform/bases";
import { setState, useStore } from "../../platform/state";
import { Tooltip } from "../../ui/Tooltip";

/**
 * What the review is compared with, at the head of the file list: press it for another. On a base
 * that isn't its pull request's, it says so.
 */
export function BaseButton() {
  const base = useStore((s) => s.data?.base);
  const own = useStore(otherThanPullRequest);
  if (!base) return null;
  const uncommitted = base === UNCOMMITTED;
  const name = uncommitted ? "uncommitted" : baseName(base);
  const label = own
    ? `Compared with ${name}, not the pull request's ${baseName(own)}. Change base`
    : uncommitted
      ? "What isn't committed yet. Change base"
      : `Compared with ${base}. Change base`;
  // Short of room, the branch keeps it, sooner beside a pull request's chip; a base to notice stays.
  // `g b` still opens it.
  const yields = own ? "" : "@max-[14rem]/head:hidden group-has-[[data-pr]]/head:@max-[17rem]/head:hidden";
  return (
    <>
      {uncommitted ? null : <span className={`shrink-0 text-caption text-ink-3 ${yields}`}>into</span>}
      <Tooltip label={label} keys="g b">
        <button
          type="button"
          aria-label={label}
          aria-haspopup="dialog"
          onClick={() => setState({ palette: "bases" })}
          className={`-mx-1 flex h-5 min-w-0 items-center rounded-chip px-1 text-caption transition hover:bg-hover hover:text-ink active:scale-97 ${yields} ${
            own ? "text-orange-ink" : "text-ink-2"
          }`}
        >
          <span
            className={`truncate underline decoration-line-strong decoration-dotted underline-offset-3 ${uncommitted ? "" : "font-mono"}`}
          >
            {name}
          </span>
        </button>
      </Tooltip>
    </>
  );
}
