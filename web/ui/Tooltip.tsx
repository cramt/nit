import { Tooltip as BaseTooltip } from "@base-ui/react/tooltip";
import type { ReactElement, ReactNode } from "react";
import { keyLabel } from "./keys";
import { useBinding } from "./useBinding";

/**
 * Base UI tooltip with nit's look. The app-wide <Tooltip.Provider> sets the delay; once one
 * tooltip is open, neighbours open instantly (Base UI's `data-instant`), so toolbars feel fast.
 */
export function Tooltip({
  label,
  keys,
  side = "bottom",
  children,
}: {
  label: string;
  keys?: string;
  side?: "top" | "bottom" | "right";
  children: ReactElement<Record<string, unknown>>;
}) {
  // A button's key is an action's: after a rebind, the hint shows the key you chose.
  const shown = useBinding(keys);
  return (
    // Esc isn't a hint's to take: it goes on to what is open under it (a panel, the composer).
    <BaseTooltip.Root
      onOpenChange={(open, change) => {
        if (!open && change.reason === "escape-key") change.allowPropagation();
      }}
    >
      <BaseTooltip.Trigger render={children} />
      <BaseTooltip.Portal>
        <BaseTooltip.Positioner side={side} sideOffset={6} collisionPadding={8} className="z-50">
          {/* One line for a name; a sentence wraps at a readable width instead of crossing the window. */}
          <BaseTooltip.Popup className="pop flex min-h-6 max-w-[min(320px,calc(100vw-16px))] items-center gap-1.5 rounded-chip bg-tooltip px-2 py-1 text-caption font-medium text-pretty text-tooltip-fg shadow-pop">
            <span className="min-w-0">{label}</span>
            {shown ? <span className="shrink-0 self-start text-tooltip-fg/60">{keyLabel(shown)}</span> : null}
          </BaseTooltip.Popup>
        </BaseTooltip.Positioner>
      </BaseTooltip.Portal>
    </BaseTooltip.Root>
  );
}

export const TooltipProvider = ({ children }: { children: ReactNode }) => (
  <BaseTooltip.Provider delay={250} closeDelay={0} timeout={400}>
    {children}
  </BaseTooltip.Provider>
);
