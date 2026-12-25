/** A comment's first line of words, for a folded one: bots open with HTML comments and tags. */
export const gist = (body: string) =>
  body
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, "")
    .split("\n")
    .map((l) =>
      l
        .replace(/^\s*(#+|>|[-*+])\s+/, "")
        .replace(/[*_`~]/g, "")
        .trim(),
    )
    .find(Boolean) ?? "";
