import { Dialog } from "@base-ui/react/dialog";
import { useState } from "react";
import { Markdown } from "../conversation/Comments";
import { api, type PackagesProblem } from "../platform/api";
import { type HoverCard as Card, HOVER_CARD_CLASS, IHoverService } from "../platform/hoverService";
import { INotificationService } from "../platform/notificationService";
import { queryClient } from "../platform/query";
import { useEvent, useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import { Enlarge, WarningTriangle, Xmark } from "../ui/icons";
import { Tooltip } from "../ui/Tooltip";

/** The hover service's card, drawn above or below its word, and the bigger dialog it opens into. */
export function HoverCard() {
  const hover = useService(IHoverService);
  const c = useEvent(hover.onDidChangeCard, () => hover.card);
  // Above the word when there is room, below it when not; never off the side of the window.
  const above = c ? c.rect.top > window.innerHeight / 3 : false;
  const gap = 4;
  return (
    <>
      {c ? (
        <div
          role="tooltip"
          className={HOVER_CARD_CLASS}
          style={{
            left: Math.max(8, Math.min(c.rect.left, window.innerWidth - 508)),
            ...(above ? { bottom: window.innerHeight - c.rect.top + gap } : { top: c.rect.bottom + gap }),
            maxHeight: Math.min(
              window.innerHeight * 0.4,
              (above ? c.rect.top : window.innerHeight - c.rect.bottom) - gap - 8,
            ),
          }}
          onPointerEnter={() => hover.setPointerInCard(true)}
          onPointerLeave={() => {
            hover.setPointerInCard(false);
            hover.leaveWord(null);
          }}
        >
          {/* Stays at the card's corner while long docs scroll under it. */}
          <IconButton
            label="Open in a bigger view"
            className="hover-card-expand size-5!"
            onClick={() => hover.expandCard()}
          >
            <Enlarge width={12} height={12} />
          </IconButton>
          <Markdown source={c.markdown} quiet />
          {c.packages ? <PackagesWarning problem={c.packages} /> : null}
        </div>
      ) : null}
      <ExpandedHoverCard />
    </>
  );
}

/**
 * Why the card's types may be `any` or wrong (the checkout's packages), and a button that installs
 * its own: with the repository's package manager, and no install scripts, which are the branch's.
 */
function PackagesWarning({ problem }: { problem: PackagesProblem }) {
  const notifications = useService(INotificationService);
  // The server says when an install another card started is under way.
  const [busy, setBusy] = useState(problem.installing);
  const [done, setDone] = useState(false);
  const install = () => {
    setBusy(true);
    void api
      .installPackages()
      .then(() => {
        // Every hover and status asked before now read the old packages.
        queryClient.removeQueries({ queryKey: ["hover"] });
        setDone(true);
        notifications.info("Packages installed");
      })
      .catch((e: Error) => notifications.error(e.message))
      .finally(() => setBusy(false));
  };
  if (done) return null;
  return (
    <div className="flex items-center gap-2 px-2 py-1.5 text-caption text-ink-2 shadow-hairline-t">
      <WarningTriangle width={12} height={12} className="shrink-0 text-orange" />
      <span className="min-w-0 flex-1">{problem.warning}</span>
      <Tooltip side="top" label={`Runs ${problem.install} in this checkout`}>
        <Button size="sm" loading={busy} onClick={install}>
          Install packages
        </Button>
      </Tooltip>
    </div>
  );
}

/**
 * The card opened in a dialog at a readable measure, for docs too long for the small card. Esc or a
 * click outside closes it, and the review's keys work again at once.
 */
function ExpandedHoverCard() {
  const hover = useService(IHoverService);
  const card = useEvent(hover.onDidChangeExpandedCard, () => hover.expandedCard);
  // The card stays drawn while the dialog fades out after closing.
  const [shown, setShown] = useState<Card | null>(card);
  if (card && card !== shown) setShown(card);
  return (
    <Dialog.Root open={!!card} onOpenChange={(open) => !open && hover.closeExpandedCard()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-[oklch(0_0_0/0.28)] transition-opacity duration-150 data-ending-style:opacity-0 data-starting-style:opacity-0" />
        <Dialog.Popup
          data-modal
          // Focus goes back to the page itself, where the review's keys are heard.
          finalFocus={() => {
            (document.activeElement as HTMLElement | null)?.blur();
            return false;
          }}
          className="fixed top-[10vh] inset-x-0 mx-auto z-50 flex max-h-[80vh] w-[min(720px,calc(100vw-32px))] flex-col rounded-window bg-overlay shadow-modal outline-none pop"
        >
          <header className="flex h-9 shrink-0 items-center gap-2 pr-1.5 pl-4 shadow-hairline-b">
            <Dialog.Title className="min-w-0 flex-1 truncate font-mono text-body text-ink-2">
              {shown?.element.textContent}
            </Dialog.Title>
            <IconButton label="Close" keys="Esc" onClick={() => hover.closeExpandedCard()}>
              <Xmark />
            </IconButton>
          </header>
          <div className="hover-card-expanded min-h-0 overflow-auto">
            {shown ? <Markdown source={shown.markdown} /> : null}
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
