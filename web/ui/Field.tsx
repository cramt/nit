import type { InputHTMLAttributes, ReactNode, Ref } from "react";

/** A one-line text field: an icon before the text, a key or a button after it. */
export function Field({
  icon,
  trailing,
  className = "",
  ref,
  ...props
}: InputHTMLAttributes<HTMLInputElement> & { icon?: ReactNode; trailing?: ReactNode; ref?: Ref<HTMLInputElement> }) {
  return (
    <label
      className={`flex h-7 items-center gap-1.5 rounded-control bg-field px-2 text-ink-3 inset-ring inset-ring-line transition hover:bg-hover focus-within:bg-transparent focus-within:text-ink focus-within:shadow-focus-field ${className}`}
    >
      {icon}
      <input
        ref={ref}
        className="h-full min-w-0 flex-1 bg-transparent text-body text-ink outline-none placeholder:text-ink-3"
        {...props}
      />
      {trailing}
    </label>
  );
}
