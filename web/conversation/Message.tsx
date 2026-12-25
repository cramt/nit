import { type HTMLAttributes, type ReactNode, type Ref, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { eachFrame } from "../base/async";
import { NavArrowRight } from "../ui/icons";

/**
 * Everything said under a line of the diff has one layout, whoever said it: your comment, a
 * finding of the co-review, a thread from GitHub, a check's annotation, a note. Two weights:
 *
 * - a card (`MessageCard` holding `Message`s) for what is read and answered;
 * - a line (`MessageLine`) for what is only there to know, which opens in place.
 *
 * One set of paddings for all of them, so they line up under each other whatever they are:
 *
 * - 12px from a message's edge to what it holds, on both sides and in every part (head, words,
 *   foot, composer). A control with a box of its own (an icon button, a ghost button) has that
 *   box 8px from the edge, so it is its glyph that lands by the 12px and not its box.
 * - 10px above and below a card's words, and 8px between the parts inside it.
 * - The words start under the mark, not beside it: they keep the card's whole width, which is
 *   what a narrow column of a split diff has least of.
 * - 720px at the widest (`MESSAGE_WIDTH`), a line length that still reads.
 *
 * The head is one line that shortens instead of wrapping, and the body is the only part that wraps.
 */

/** The widest anything said under a line gets. */
export const MESSAGE_WIDTH = "max-w-[720px]";

/** Who is speaking, in the 20px every message starts with. */
export const Mark = {
  /** A comment of yours that isn't posted yet. */
  you: (
    <span className="flex size-5 shrink-0 items-center justify-center rounded-full bg-orange/15" aria-hidden>
      <span className="size-1.5 rounded-full bg-orange" />
    </span>
  ),
  // A glass marble in nit's accent (`.marble`, overlays.css).
  ai: <span className="marble size-5 shrink-0 rounded-full" aria-hidden />,
};

type FrameProps = HTMLAttributes<HTMLElement> & {
  focused?: boolean;
  ref?: Ref<HTMLElement>;
  children: ReactNode;
};

/** The frame of a message that is read and answered. `accent` marks one the co-review proposed. */
export function MessageCard({
  focused = false,
  accent = false,
  className = "",
  children,
  ref,
  ...props
}: FrameProps & { accent?: boolean }) {
  return (
    <section
      ref={ref}
      className={`@container/message ${MESSAGE_WIDTH} overflow-hidden rounded-card bg-surface transition-shadow duration-150 ${
        focused ? "shadow-focus-card" : accent ? "shadow-raised-accent" : "shadow-raised"
      } ${className}`}
      {...props}
    >
      {children}
    </section>
  );
}

/** A reply inside its thread's card: no frame of its own, only the focus shown. */
export function ReplyFrame({ focused = false, className = "", children, ref, ...props }: FrameProps) {
  return (
    <section ref={ref} className={`rounded-control ${focused ? "bg-hover" : ""} ${className}`} {...props}>
      {children}
    </section>
  );
}

/**
 * One message: its mark, a head of one line (who, in what state, when; one chip and its actions
 * at the end), and under it whatever it says. Several in a card are a thread.
 */
export function Message({
  mark,
  name,
  state,
  time,
  chip,
  actions,
  children,
}: {
  mark: ReactNode;
  name: ReactNode;
  /** Beside the name, quieter: "Pending", "Lines 3–9". */
  state?: ReactNode;
  time?: ReactNode;
  /** The one thing to see at a glance. */
  chip?: ReactNode;
  /** At the head's end: shown with the pointer or the focus on the card. */
  actions?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="group/message px-3 py-2.5">
      <div className="flex h-5 items-center gap-2.5 text-caption">
        {mark}
        <span className="flex min-w-0 flex-1 items-center gap-1.5">
          <span className="shrink-0 font-medium text-ink">{name}</span>
          {state ? <span className="min-w-0 truncate text-ink-3">{state}</span> : null}
          {time ? (
            <span className="shrink-0 text-ink-3 before:mr-1.5 before:content-['·'] @max-[18rem]/message:hidden">
              {time}
            </span>
          ) : null}
        </span>
        {chip ? <span className="flex shrink-0 items-center gap-1">{chip}</span> : null}
        {actions ? <span className="-my-1 -mr-1 flex shrink-0 items-center gap-0.5">{actions}</span> : null}
      </div>
      {children ? <div className="mt-2">{children}</div> : null}
    </div>
  );
}

/** A card's foot: what to do with it, under a hairline. */
export const MessageFoot = ({ children }: { children: ReactNode }) => (
  <div className="flex min-h-9 flex-wrap items-center gap-1 bg-inset px-2 py-1 shadow-hairline-t">{children}</div>
);

/**
 * Something only there to know, as one quiet line on the same edge as the cards: a mark, what it
 * is, and its first words. When there is more (`children`), a click opens it in place.
 */
export function MessageLine({
  mark,
  label,
  text,
  trailing,
  open,
  onToggle,
  onClick,
  children,
}: {
  mark: ReactNode;
  label: ReactNode;
  text?: ReactNode;
  /** At the line's end: a count, or the one thing to do (a button there takes `-mr-1`, as a box does). */
  trailing?: ReactNode;
  open?: boolean;
  onToggle?: () => void;
  /** For a line that goes somewhere instead of opening. */
  onClick?: () => void;
  children?: ReactNode;
}) {
  const press = onToggle ?? onClick;
  return (
    <div className={`${MESSAGE_WIDTH} rounded-control text-caption ring ring-line`}>
      <div className="flex min-h-8 items-center gap-2 pr-3">
        <button
          type="button"
          aria-expanded={onToggle ? !!open : undefined}
          onClick={press}
          disabled={!press}
          className="flex min-h-8 min-w-0 flex-1 items-center gap-2.5 rounded-control py-1 pl-3 text-left text-ink-3 outline-none transition-colors enabled:hover:text-ink-2 focus-visible:text-ink-2 disabled:opacity-100"
        >
          <span className="flex size-5 shrink-0 items-center justify-center [&_svg]:size-3.5">{mark}</span>
          <span className="shrink-0 font-medium text-ink-2">{label}</span>
          {text && !open ? <span className="min-w-0 truncate">{text}</span> : null}
          {onToggle ? (
            <NavArrowRight
              width={12}
              height={12}
              className={`ml-auto shrink-0 transition-transform ${open ? "rotate-90" : ""}`}
            />
          ) : null}
        </button>
        {trailing}
      </div>
      {open && children ? <div className="px-3 pt-0.5 pb-2.5 text-body text-ink-2">{children}</div> : null}
    </div>
  );
}

/**
 * The two halves of a message's row in a split diff, each with the column it is in, and the layer
 * over the diff the message is drawn in.
 */
type Half = { row: HTMLElement; column: HTMLElement };
type Span = { layer: HTMLElement; halves: [Half, Half] };

/**
 * Where a column shows a message: from the end of its line numbers to its own right edge. The
 * row doesn't say: it is as wide as the column's longest line and moves when the column is
 * scrolled sideways, and a message sized by it runs under whatever is beside the diff.
 */
function shown({ row, column }: Half) {
  return { left: row.getBoundingClientRect().left + column.scrollLeft, right: column.getBoundingClientRect().right };
}

/**
 * In a split diff the library gives a message the column of its side and clips what is wider,
 * and keeps an empty row of the same height in the other column. Those two rows together are
 * where the message can be as wide as the diff: this finds them from the message's own place,
 * and the layer over the diff (made the first time) that it is drawn in. Null in a unified diff.
 */
function spanOf(el: HTMLElement): Span | null {
  const row = el.closest<HTMLElement>("[slot]")?.assignedSlot?.closest<HTMLElement>("[data-line-annotation]");
  const pre = row?.closest("pre");
  if (!row || pre?.getAttribute("data-diff-type") !== "split") return null;
  const key = row.getAttribute("data-line-annotation");
  const other = [...pre.querySelectorAll<HTMLElement>("[data-line-annotation]")].find(
    (r) => r !== row && r.getAttribute("data-line-annotation") === key,
  );
  const root = pre.getRootNode();
  const frame = root instanceof ShadowRoot ? root.host.parentElement : null;
  const [column, beside] = [row.closest<HTMLElement>("code"), other?.closest<HTMLElement>("code")];
  if (!other || !frame || !column || !beside) return null;
  let layer = frame.querySelector<HTMLElement>(":scope > [data-message-layer]");
  if (!layer) {
    layer = document.createElement("div");
    layer.setAttribute("data-message-layer", "");
    layer.style.cssText = "position:absolute;inset:0;pointer-events:none;z-index:1";
    frame.append(layer);
  }
  return {
    layer,
    halves: [
      { row, column },
      { row: other, column: beside },
    ],
  };
}

/** Keeps `holder` drawn over the message's row in a split diff, or in `el` itself otherwise: once now, then each frame. */
function follow(el: HTMLDivElement, holder: HTMLDivElement) {
  let span: Span | null = null;
  const place = () => {
    if (!span?.halves.every((h) => h.row.isConnected)) span = spanOf(el);
    if (!span) {
      if (holder.parentElement !== el) {
        holder.style.cssText = "";
        el.style.height = "";
        el.append(holder);
      }
      return;
    }
    if (holder.parentElement !== span.layer) span.layer.append(holder);
    const frame = span.layer.getBoundingClientRect();
    const [a, b] = span.halves.map(shown);
    const left = Math.min(a.left, b.left);
    // Its own place gives the top: a line can hold several messages, one under the other.
    const top = el.getBoundingClientRect().top;
    const css = `position:absolute;pointer-events:auto;top:${Math.round(top - frame.top)}px;left:${Math.round(left - frame.left)}px;width:${Math.round(Math.max(a.right, b.right) - left)}px`;
    if (holder.style.cssText !== css) holder.style.cssText = css;
    // Its place in the column is as tall as it is drawn, which is what the library reads.
    const height = `${holder.offsetHeight}px`;
    if (el.style.height !== height) el.style.height = height;
  };
  place();
  const following = eachFrame(place);
  return {
    dispose() {
      following.dispose();
      holder.remove();
    },
  };
}

/**
 * The room every message on the diff keeps around itself, and nit's own type in place of the
 * code's. In a split diff it also lets the message be as wide as both columns: what it holds is
 * drawn in a layer over the diff, across the message's row and the empty row beside it, while its
 * own place in the column keeps the height. The message is followed there frame by frame, since
 * only layout knows where its row is; in a unified diff it stays where it is.
 */
export function MessageSlot({ children }: { children: ReactNode }) {
  const here = useRef<HTMLDivElement>(null);
  // What the message is drawn in: one element for its whole life, moved between its own place
  // and the layer, so what it holds (a composer's text, an open fold) is never mounted again.
  const [holder] = useState(() => document.createElement("div"));
  useLayoutEffect(() => {
    const el = here.current;
    if (!el) return;
    // Every message on screen reads its place once a frame. Cheap for the handful a file
    // shows; if a file ever shows hundreds, follow with observers on the rows instead.
    const following = follow(el, holder);
    return () => following.dispose();
  }, [holder]);
  return <div ref={here}>{createPortal(<div className="px-2 py-1.5 font-sans">{children}</div>, holder)}</div>;
}
