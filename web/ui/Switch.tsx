/** On or off. Disabled, it shows its value faded and doesn't change. */
export function Switch({
  on,
  onChange,
  label,
  disabled = false,
}: {
  on: boolean;
  onChange: (on: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!on)}
      className="group relative h-4.5 w-7.5 shrink-0 rounded-full bg-line-strong transition duration-150 aria-checked:bg-accent-solid disabled:opacity-45"
    >
      <span className="absolute top-0.5 left-0.5 size-3.5 rounded-full bg-white shadow-sm transition duration-150 group-aria-checked:translate-x-3" />
    </button>
  );
}
