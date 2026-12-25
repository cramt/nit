/** What went wrong, in the error's own words. */
export const reasonOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/**
 * The page couldn't reach nit's server: a request that failed, or a part of the page that didn't
 * load (as Chrome, Firefox and Safari each say it). Anything else broke in the page itself.
 */
export const isUnreachable = (error: unknown) =>
  error instanceof TypeError &&
  /failed to fetch|networkerror|load failed|dynamically imported module|module script failed/i.test(error.message);
