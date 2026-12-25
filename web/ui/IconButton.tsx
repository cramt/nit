import type { ButtonHTMLAttributes, MouseEvent, ReactNode } from "react";
import { EXPLAINED_OFF, usePending } from "./Button";
import { IconContext } from "./icons";
import { Spinner } from "./Spinner";
import { Tooltip } from "./Tooltip";

type IconButtonProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "onClick"> & {
  label: string;
  /** Returning a promise shows a spinner in the icon's place until it settles (see `Button`). */
  onClick?: (event: MouseEvent<HTMLButtonElement>) => unknown;
  /** Work the button didn't start is under way. */
  loading?: boolean;
  keys?: string;
  /** `danger` turns red under the pointer; `good` and `bad` are green and red at rest, for a yes and a no. */
  tone?: "default" | "danger" | "good" | "bad";
  size?: "md" | "sm";
  side?: "top" | "bottom";
  /** Its label says why it is disabled: it stays in reach of the pointer and Tab (see `Button`). */
  explained?: boolean;
  children: ReactNode;
};

/** What each tone does under the pointer: the yes and the no take a wash of their own colour. */
const HOVER = {
  default: "hover:bg-hover hover:text-ink active:bg-pressed",
  danger: "hover:bg-hover hover:text-red active:bg-pressed",
  good: "hover:bg-green-tint",
  bad: "hover:bg-red-tint",
};

/** An icon alone in a button is 16px (14 in the small button); beside text it is the page's 14. */
const ICON = {
  md: { size: 16 },
  sm: { size: 14 },
};

export function IconButton({
  label,
  keys,
  tone = "default",
  size = "md",
  side,
  className = "",
  children,
  disabled,
  explained = false,
  loading = false,
  onClick,
  ...props
}: IconButtonProps) {
  const [pending, click] = usePending(onClick);
  const busy = loading || pending;
  const off = !!disabled && explained;
  return (
    <Tooltip label={label} keys={keys} side={side}>
      <button
        type="button"
        aria-label={label}
        className={`flex shrink-0 items-center justify-center rounded-control transition ${
          tone === "good" ? "text-green" : tone === "bad" ? "text-red" : "text-ink-2"
        } ${size === "sm" ? "size-6" : "size-7"} ${
          off ? EXPLAINED_OFF : busy ? "cursor-default" : `active:scale-97 ${HOVER[tone]}`
        } ${className}`}
        {...props}
        disabled={disabled && !explained}
        aria-disabled={off || undefined}
        aria-busy={busy || undefined}
        onClick={off || busy ? undefined : click}
      >
        {busy ? <Spinner /> : <IconContext.Provider value={ICON[size]}>{children}</IconContext.Provider>}
      </button>
    </Tooltip>
  );
}
