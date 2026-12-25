import type { HTMLAttributes, ReactNode } from "react";

/** One meaning each: accent is yours or selected, green added or done, orange a draft or changed, red removed or failed. */
const TONES = {
  neutral: "bg-field text-ink-2 inset-ring inset-ring-line",
  accent: "bg-accent-tint text-accent-ink",
  green: "bg-green-tint text-green-ink",
  orange: "bg-orange-tint text-orange-ink",
  red: "bg-red-tint text-red-ink",
};
export type ChipTone = keyof typeof TONES;

/** A small label or count: 20px high, the micro size. `mono` for figures that line up. */
export function Chip({
  tone = "neutral",
  mono = false,
  className = "",
  children,
  ...props
}: HTMLAttributes<HTMLSpanElement> & { tone?: ChipTone; mono?: boolean; children: ReactNode }) {
  return (
    <span
      className={`inline-flex h-5 shrink-0 items-center gap-1 rounded-chip px-1.5 text-micro font-medium whitespace-nowrap ${
        mono ? "font-mono tabular-nums" : ""
      } ${TONES[tone]} ${className}`}
      {...props}
    >
      {children}
    </span>
  );
}
