import type { Reply } from "../platform/types";

/** The last exchange: what you said and what was answered, whichever came last. */
const LAST = 2;

/**
 * The messages of a thread that fold: all between your comment and the last exchange. One alone
 * stays, since the line in its place would take nearly as much room.
 */
export const earlierOf = (replies: Reply[]) => (replies.length >= LAST + 2 ? replies.slice(0, -LAST) : []);
