import { getState, setState } from "../platform/state";

type Side = "review" | "pr";
const OPEN = { review: "reviewOpen", pr: "prOpen" } as const;

/** Opens the review sheet or the pull request panel, in place of the other one. */
export function openSheet(side: Side) {
  setState({ [OPEN[side]]: true, [OPEN[side === "review" ? "pr" : "review"]]: false });
}

/** Opens it, or closes it when it is open. */
export function toggleSheet(side: Side) {
  if (getState()[OPEN[side]]) setState({ [OPEN[side]]: false });
  else openSheet(side);
}

/**
 * Opens the pull request panel at your review, its verdict in view and focused: for a verdict
 * picked elsewhere (the palette's Approve…). A pull request nit can't read has no review to
 * show; its panel says why.
 */
export function openAtYourReview() {
  if (getState().github?.status === "ready") {
    setState({ prAtReview: true });
  }
  openSheet("pr");
}
