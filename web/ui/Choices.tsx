import type { ReactNode } from "react";

/**
 * One choice of a few: in one row, a round mark on the
 * one picked. Native radios underneath, so the arrow keys move between them.
 */
export function Choices<T extends string>({
  name,
  label,
  value,
  onChange,
  options,
}: {
  name: string;
  /** What the choice decides, for a screen reader. */
  label: string;
  value: T;
  onChange: (value: T) => void;
  /** A disabled option shows, faded, and can't be picked: say why beside the choices. */
  options: { value: T; label: ReactNode; disabled?: boolean }[];
}) {
  return (
    <fieldset className="flex flex-wrap items-center gap-1">
      <legend className="sr-only">{label}</legend>
      {options.map((o) => (
        <label
          key={o.value}
          className="group flex h-7 cursor-pointer items-center gap-2 rounded-control px-2 text-caption font-medium text-ink-2 transition has-enabled:active:scale-97 hover:bg-hover has-checked:bg-selected has-checked:text-ink has-disabled:cursor-default has-disabled:opacity-45 has-disabled:hover:bg-transparent has-focus-visible:shadow-focus-field"
        >
          <input
            type="radio"
            name={name}
            value={o.value}
            checked={o.value === value}
            disabled={o.disabled}
            onChange={() => onChange(o.value)}
            className="sr-only"
          />
          <span className="flex size-3.5 shrink-0 items-center justify-center rounded-full ring ring-line-strong transition-colors group-has-checked:bg-accent-solid group-has-checked:ring-accent-solid">
            <span className="size-1.5 rounded-full bg-on-accent opacity-0 transition-opacity group-has-checked:opacity-100" />
          </span>
          {o.label}
        </label>
      ))}
    </fieldset>
  );
}
