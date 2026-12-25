/** Work under way, where there is room for 12px. */
export const Spinner = ({ className = "" }: { className?: string }) => (
  <span
    aria-hidden
    className={`size-3 shrink-0 animate-spin rounded-full border-2 border-line-strong border-t-ink-2 ${className}`}
  />
);

/** A line of text that has not arrived yet. */
export const Skeleton = ({ className = "" }: { className?: string }) => (
  <span aria-hidden className={`block h-2 animate-pulse rounded-full bg-selected ${className}`} />
);
