import { type FormEvent, useEffect, useState } from "react";
import { api } from "../platform/api";
import { baseName, UNCOMMITTED } from "../platform/bases";
import { IReviewService } from "../platform/reviewService";
import { setState, useStore } from "../platform/state";
import { useService } from "../platform/useService";
import { UpdateBadge } from "../settings/UpdateBadge";
import { Button } from "../ui/Button";
import { AllReviews, EmptyState } from "../ui/EmptyState";
import { Field } from "../ui/Field";
import { GitCompare } from "../ui/icons";

/**
 * A review with nothing in it. It says what was compared, fills itself in when the code changes,
 * and takes another branch, commit or pull request to review in the same folder.
 */
export function EmptyReview() {
  const review = useService(IReviewService);
  const branch = useStore((s) => s.data?.branch);
  const base = useStore((s) => s.data?.base);
  const stale = useStore((s) => s.stale);
  const [target, setTarget] = useState("");
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Nothing here to lose: a change underneath is read at once, with no bar to click.
  useEffect(() => {
    if (stale) void review.refreshFromCode();
  }, [stale, review]);

  const open = async (e: FormEvent) => {
    e.preventDefault();
    const wanted = target.trim();
    if (!wanted || opening) return;
    setOpening(true);
    setError(null);
    try {
      const { id } = await api.openOther(wanted);
      location.assign(`/r/${id}/`);
    } catch (err) {
      setOpening(false);
      setError(err instanceof Error ? err.message : "nit couldn't open that.");
    }
  };

  return (
    <>
      {/* Where the file list's foot would have it: an update on its way is said on this screen too. */}
      <div className="fixed bottom-2 left-2">
        <UpdateBadge />
      </div>
      <EmptyState
        icon={<GitCompare />}
        title={base === UNCOMMITTED ? "No uncommitted changes" : `No changes against ${baseName(base ?? "")}`}
        body={`${branch && base !== UNCOMMITTED ? `${branch} matches it. ` : ""}New edits and commits show here.`}
        actions={
          <>
            <form onSubmit={open} className="flex w-full items-center gap-2">
              <Field
                autoFocus
                className="min-w-0 flex-1"
                aria-label="Review something else"
                aria-invalid={error ? true : undefined}
                placeholder="Branch, commit or pull request"
                spellCheck={false}
                value={target}
                onChange={(e) => {
                  setTarget(e.target.value);
                  setError(null);
                }}
              />
              <Button type="submit" tone="primary" loading={opening} disabled={!target.trim()}>
                Review
              </Button>
            </form>
            {error ? (
              <p role="alert" className="w-full text-left text-caption text-red">
                {error}
              </p>
            ) : null}
            <Button tone="ghost" onClick={() => setState({ palette: "bases" })}>
              Change base
            </Button>
            <AllReviews tone="ghost" />
          </>
        }
      />
    </>
  );
}
