/**
 * What the file tree lets the rest of the page do while it is drawn: ChangedTree sets each when
 * it mounts and clears it when it goes. Apart from the tree, so a key or the palette reaches it
 * without loading the tree's code.
 */
export const tree: {
  /** Opens the tree's filter box (/). */
  openSearch: (() => void) | null;
  /**
   * Brings `path`'s row into the middle of the tree, whatever hid it: the filter is cleared and
   * the folders above it opened. False when the tree doesn't hold the path.
   */
  reveal: ((path: string) => boolean) | null;
  /** Closes every folder of the tree, or opens them all. */
  fold: ((open: boolean) => void) | null;
} = { openSearch: null, reveal: null, fold: null };
