import type { ReactNode } from "react";
import { setState } from "../platform/state";

/**
 * A side panel in a narrow window: over the code, against its own edge, with the rest dimmed.
 * A click on the dimmed part or Esc closes it; it opens with no animation, from a key.
 */
export function Overlay({ side, children }: { side: "left" | "right"; children: ReactNode }) {
  return (
    <div className={`fixed inset-0 z-40 flex ${side === "right" ? "justify-end" : ""}`}>
      <button
        type="button"
        tabIndex={-1}
        aria-label="Close the panel"
        onClick={() => setState({ overlay: null })}
        className="absolute inset-0 bg-[oklch(0_0_0/0.28)]"
      />
      <div className="relative flex h-full shadow-modal">{children}</div>
    </div>
  );
}
