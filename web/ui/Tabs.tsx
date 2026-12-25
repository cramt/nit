import { Tabs as Base } from "@base-ui/react/tabs";
import type { ReactNode } from "react";

/**
 * Tabs for a panel that shows one of several things: names in a row on the panel's hairline, and
 * a bar under the one that is open, which slides to the next. Arrow keys move between them. For a
 * filter of one list ("All / Changed") use TextSegmented: that narrows what is shown, this swaps it.
 * It fills the height of the row it is in, so the bar sits on that row's bottom edge.
 */
export function Tabs<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  /** `count`: how many things wait behind the tab. */
  options: { value: T; label: string; count?: ReactNode }[];
  onChange: (v: T) => void;
  label: string;
}) {
  return (
    <Base.Root value={value} onValueChange={(v) => onChange(v as T)} className="min-w-0 self-stretch">
      <Base.List aria-label={label} className="relative flex h-full min-w-0 items-stretch gap-3.5">
        {options.map((o) => (
          <Base.Tab
            key={o.value}
            value={o.value}
            className="flex min-w-0 items-center gap-1.5 rounded-chip text-body font-medium text-ink-3 transition-colors hover:text-ink-2 data-active:text-ink"
          >
            <span className="truncate">{o.label}</span>
            {o.count ? <span className="shrink-0 text-caption text-accent-ink tabular-nums">{o.count}</span> : null}
          </Base.Tab>
        ))}
        <Base.Indicator className="absolute bottom-0 left-(--active-tab-left) h-0.5 w-(--active-tab-width) rounded-full bg-ink transition-[left,width] duration-200" />
      </Base.List>
    </Base.Root>
  );
}
