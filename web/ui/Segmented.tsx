import { Toggle } from "@base-ui/react/toggle";
import { ToggleGroup } from "@base-ui/react/toggle-group";
import type { ReactNode } from "react";
import { Tooltip } from "./Tooltip";

/** A single-choice icon switch (Base UI ToggleGroup): arrow keys move between options. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: { value: T; label: string; icon: ReactNode; keys?: string }[];
  onChange: (v: T) => void;
  label: string;
}) {
  return (
    <ToggleGroup
      aria-label={label}
      value={[value]}
      onValueChange={(v) => {
        if (v[0]) onChange(v[0] as T);
      }}
      className="flex h-7 items-center gap-px rounded-control bg-field p-0.5 inset-ring inset-ring-line"
    >
      {options.map((o) => (
        <Tooltip key={o.value} label={o.label} keys={o.keys}>
          <Toggle
            value={o.value}
            aria-label={o.label}
            className="flex h-6 w-7 items-center justify-center rounded-chip text-ink-2 transition-colors hover:text-ink data-pressed:bg-overlay data-pressed:text-ink data-pressed:shadow-raised"
          >
            {o.icon}
          </Toggle>
        </Tooltip>
      ))}
    </ToggleGroup>
  );
}

/** A text switch for filters ("All / Changed"), same Base UI ToggleGroup underneath. */
export function TextSegmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  /** A disabled option shows, faded, and can't be picked: say why beside the control. */
  options: { value: T; label: ReactNode; disabled?: boolean }[];
  onChange: (v: T) => void;
  label: string;
}) {
  return (
    <ToggleGroup
      aria-label={label}
      value={[value]}
      onValueChange={(v) => {
        if (v[0]) onChange(v[0] as T);
      }}
      className="flex items-center gap-0.5"
    >
      {options.map((o) => (
        <Toggle
          key={o.value}
          value={o.value}
          disabled={o.disabled}
          className="h-6 rounded-chip px-2 text-caption font-medium text-ink-3 transition-colors enabled:hover:text-ink disabled:opacity-45 data-pressed:bg-selected data-pressed:text-ink"
        >
          {o.label}
        </Toggle>
      ))}
    </ToggleGroup>
  );
}
