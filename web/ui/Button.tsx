import {
  type ButtonHTMLAttributes,
  Children,
  isValidElement,
  type MouseEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import { disposableTimeout } from "../base/async";
import { Spinner } from "./Spinner";

/** Each tone at rest, and what it does under the pointer. */
const TONES = {
  secondary: ["bg-surface text-ink shadow-raised", "hover:wash-hover active:wash-pressed"],
  primary: ["bg-accent-solid text-on-accent shadow-solid", "hover:bg-accent-solid-hover"],
  ghost: ["text-ink-2", "hover:bg-hover hover:text-ink active:bg-pressed"],
};
/** Off, yet still found by the pointer and the Tab key: the look every disabled button has (base.css). */
export const EXPLAINED_OFF = "cursor-default opacity-45";
const SIZES = { md: "h-7 px-2.5 text-body", sm: "h-6 px-2 text-caption" };
/** The spinner on each tone: its track and its moving part read against the button's own colour. */
const SPIN = {
  secondary: "",
  primary: "border-on-accent/30 border-t-on-accent",
  ghost: "",
};

/** Work quicker than this shows no spinner: one that flashes for a frame reads as a glitch. */
const SPINNER_AFTER_MS = 150;

/**
 * A click whose handler returns a promise is work under way until that promise settles, either
 * way: no second click is taken meanwhile, and `pending` turns true once it has run long enough
 * to be worth saying.
 */
export function usePending<E>(onClick: ((event: E) => unknown) | undefined) {
  const [pending, setPending] = useState(false);
  const working = useRef(false);
  const mounted = useRef(true);
  useEffect(
    () => () => {
      mounted.current = false;
    },
    [],
  );
  const click = (event: E) => {
    if (working.current) return;
    const result = onClick?.(event);
    if (!(result instanceof Promise)) return;
    working.current = true;
    const show = disposableTimeout(() => mounted.current && setPending(true), SPINNER_AFTER_MS);
    void result
      .catch(() => {})
      .finally(() => {
        show.dispose();
        working.current = false;
        if (mounted.current) setPending(false);
      });
  };
  return [pending, click] as const;
}

/**
 * A text button. `sm` is for bars and cards, where the row is 36px or the button sits in text.
 *
 * Loading: a click whose handler returns a promise shows a spinner until it settles, and takes
 * no second click; `loading` says the same for work the button didn't start. The spinner stands
 * where the button's icon was, or over its label when it has none, so the button keeps its width.
 *
 * `explained`: its tooltip says why it is disabled. A disabled button takes no pointer and no
 * focus, so that reason would never show: an explained one is `aria-disabled` instead. It looks
 * off and does nothing, and hover and Tab still reach it.
 */
export function Button({
  children,
  tone = "secondary",
  size = "md",
  className = "",
  disabled,
  explained = false,
  loading = false,
  onClick,
  ...props
}: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "onClick"> & {
  tone?: keyof typeof TONES;
  size?: keyof typeof SIZES;
  explained?: boolean;
  loading?: boolean;
  /** Returning a promise shows the button as loading until it settles. */
  onClick?: (event: MouseEvent<HTMLButtonElement>) => unknown;
  children: ReactNode;
}) {
  const [pending, click] = usePending(onClick);
  const busy = loading || pending;
  const off = !!disabled && explained;
  const [rest, live] = TONES[tone];
  const parts = Children.toArray(children);
  // An icon leads the label: the spinner takes its place. Else it sits over the label.
  const icon = isValidElement(parts[0]) && parts.length > 1;
  return (
    <button
      type="button"
      className={`relative inline-flex shrink-0 items-center gap-1.5 rounded-control font-medium whitespace-nowrap transition ${SIZES[size]} ${rest} ${
        off ? EXPLAINED_OFF : busy ? "cursor-default" : `active:scale-97 ${live}`
      } ${className}`}
      {...props}
      disabled={disabled && !explained}
      aria-disabled={off || undefined}
      aria-busy={busy || undefined}
      onClick={off || busy ? undefined : click}
    >
      {busy && icon ? <Spinner className={SPIN[tone]} /> : null}
      {busy && icon ? parts.slice(1) : busy ? <span className="opacity-0">{children}</span> : children}
      {busy && !icon ? (
        <span className="absolute inset-0 flex items-center justify-center">
          <Spinner className={SPIN[tone]} />
        </span>
      ) : null}
    </button>
  );
}

/** A key beside a button's label: quieter than the label, in the button's own colour. */
export const ButtonKey = ({ tone = "ghost", children }: { tone?: "primary" | "ghost"; children: ReactNode }) => (
  <span className={`font-normal ${tone === "primary" ? "text-on-accent-2" : "text-ink-3"}`}>{children}</span>
);
