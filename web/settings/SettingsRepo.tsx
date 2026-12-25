import { createContext, use } from "react";
import { pageReview } from "../platform/api";
import { Select } from "./SettingsControls";

/**
 * The repository Settings shows what's its own for (its language servers, its commands, what
 * co-review learned there), as a review of it by id. In a review, that review's, with nothing to
 * choose; on the Settings page, the one picked (`?repo=`, else your latest), null before nit has
 * reviewed anything. Everything else in Settings is nit's, the same for every repository.
 */
export type SettingsRepo = {
  review: string | null;
  choices: { value: string; label: string }[];
  choose?: (review: string) => void;
};

export const SettingsRepoContext = createContext<SettingsRepo>({ review: pageReview, choices: [] });

export const useSettingsRepo = () => use(SettingsRepoContext);

/** Which repository a section is for, beside it: only on the Settings page, where there's a choice. */
export function RepoPicker() {
  const { review, choices, choose } = useSettingsRepo();
  if (!choose || !review || !choices.length) return null;
  return <Select label="Repository" prefix="For" value={review} options={choices} onChange={choose} />;
}
