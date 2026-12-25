import { Dialog } from "@base-ui/react/dialog";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { IClipboardService } from "../platform/clipboardService";
import { INotificationService } from "../platform/notificationService";
import { claudeAuthQuery } from "../platform/query";
import { setState, useStore } from "../platform/state";
import { useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import { Copy, Sparks } from "../ui/icons";
import { Waiting } from "../ui/Working";

/** Says Claude needs signing in; `retry` runs again once it is. */
export function SignInDialog() {
  const open = useStore((s) => s.signIn);
  if (!open) return null;
  return <SignIn retry={open.retry} />;
}

/**
 * What the dialog does with Claude Code's sign-in status (`undefined` until read since it opened):
 * waits for it, reruns the job once a sign-in is seen to happen, or, when it reads as signed in
 * without having been signed out, says so and leaves the rerun to you. That login is the one that
 * expired, so rerunning on it on its own would fail the same way, and open this again, for ever.
 */
export function signInStep(wasSignedOut: boolean, loggedIn: boolean | undefined): "wait" | "retry" | "signedIn" {
  if (!loggedIn) return "wait";
  return wasSignedOut ? "retry" : "signedIn";
}

/**
 * Claude Code's login expired (or never happened). nit doesn't sign you in itself: you sign in to
 * Claude Code the usual way, and this notices when you have and carries on. Or use an API key.
 */
function SignIn({ retry }: { retry: (() => void) | null }) {
  const clipboard = useService(IClipboardService);
  const notifications = useService(INotificationService);
  // Watch for the login to land; a terminal sign-in takes a minute, so every two seconds is plenty.
  const auth = useQuery({ ...claudeAuthQuery, refetchInterval: 2000 });
  const loggedIn = auth.isFetchedAfterMount ? auth.data?.loggedIn : undefined;
  const [wasSignedOut, setWasSignedOut] = useState(false);
  if (loggedIn === false && !wasSignedOut) setWasSignedOut(true);
  const step = signInStep(wasSignedOut, loggedIn);
  useEffect(() => {
    if (step !== "retry") return;
    setState({ signIn: null });
    notifications.notify("Signed in to Claude");
    retry?.();
  }, [step, retry, notifications]);

  const close = () => setState({ signIn: null });
  const tryAgain = () => {
    close();
    retry?.();
  };
  const useKey = () => setState({ signIn: null, settingsOpen: true, settingsSection: "reviewer" });

  return (
    <Dialog.Root open onOpenChange={(o) => !o && close()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-[oklch(0_0_0/0.28)] transition-opacity duration-150 data-ending-style:opacity-0 data-starting-style:opacity-0" />
        <Dialog.Popup
          data-modal
          className="fixed top-[22vh] inset-x-0 mx-auto z-50 w-[min(440px,calc(100vw-32px))] rounded-window bg-overlay p-5 shadow-modal outline-none pop"
        >
          <div className="mb-3 flex size-8 items-center justify-center rounded-control bg-accent-tint text-accent-ink">
            <Sparks width={16} height={16} />
          </div>
          <Dialog.Title className="text-title font-medium text-ink">Claude needs signing in</Dialog.Title>
          <Dialog.Description className="mt-1.5 text-body text-ink-2">
            nit runs Claude with Claude Code's login, and it has expired. Sign in to Claude Code
            {retry ? " and nit picks up where you left off." : "."}
          </Dialog.Description>

          <ol className="mt-4 space-y-2 rounded-card bg-inset p-3 text-body text-ink-2 inset-ring inset-ring-line">
            <li className="flex items-center gap-2">
              <span className="w-4 shrink-0 text-ink-3 tabular-nums">1</span>
              In a terminal, run
              <code className="rounded-chip bg-field px-1.5 py-0.5 font-mono text-caption text-ink inset-ring inset-ring-line">
                claude
              </code>
              <IconButton label="Copy the command" onClick={() => clipboard.copy("claude", "the command")}>
                <Copy />
              </IconButton>
            </li>
            <li className="flex items-center gap-2">
              <span className="w-4 shrink-0 text-ink-3 tabular-nums">2</span>
              Type
              <code className="rounded-chip bg-field px-1.5 py-0.5 font-mono text-caption text-ink inset-ring inset-ring-line">
                /login
              </code>
              and finish in your browser.
            </li>
          </ol>

          {step === "signedIn" ? (
            <p className="mt-3 text-caption text-ink-3">
              Claude Code says it's signed in, but Claude turned its login down. Sign in again, then try again.
            </p>
          ) : (
            <Waiting className="mt-3 text-caption">Waiting for Claude Code's login</Waiting>
          )}

          <div className="mt-5 flex items-center gap-2">
            <Button tone="ghost" onClick={useKey}>
              Use an API key instead
            </Button>
            <Button tone="secondary" className="ml-auto" onClick={close}>
              Not now
            </Button>
            {step === "signedIn" && retry ? (
              <Button tone="primary" onClick={tryAgain}>
                Try again
              </Button>
            ) : null}
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
