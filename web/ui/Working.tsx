import { type ReactNode, useEffect, useState } from "react";
import { disposableInterval } from "../base/async";

/** The pixel grid drawn beside work under way (`.pixels`, overlays.css). */
export const Pixels = () => (
  <span className="pixels" aria-hidden="true">
    {Array.from({ length: 9 }, (_, i) => (
      // biome-ignore lint/suspicious/noArrayIndexKey: nine fixed cells
      <i key={i} />
    ))}
  </span>
);

/** Words for work under way, with a light passing over them (`.shimmer`, overlays.css). */
export const Shimmer = ({ children, className = "" }: { children: ReactNode; className?: string }) => (
  <span className={`shimmer ${className}`}>{children}</span>
);

/** A wait told in words, such as "Reading the notes": the pixel loader, then the words shimmering. */
export const Waiting = ({ children, className = "" }: { children: ReactNode; className?: string }) => (
  <output className={`flex items-center gap-2 ${className}`}>
    <Pixels />
    <Shimmer>{children}</Shimmer>
  </output>
);

/** "0:42", "12:05": how long since `since` (ms), ticking each second. */
export function Elapsed({ since, className = "" }: { since: number; className?: string }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const ticking = disposableInterval(() => setNow(Date.now()), 1000);
    return () => ticking.dispose();
  }, []);
  const s = Math.max(0, Math.floor((now - since) / 1000));
  return (
    <span className={`font-mono tabular-nums ${className}`}>
      {Math.floor(s / 60)}:{String(s % 60).padStart(2, "0")}
    </span>
  );
}
