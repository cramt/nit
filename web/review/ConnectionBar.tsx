import { IClipboardService } from "../platform/clipboardService";
import { IConnectionService } from "../platform/connectionService";
import { useStore } from "../platform/state";
import { useEvent, useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { Spinner } from "../ui/Spinner";

/**
 * nit's server stopped answering: a bar in the top bar's middle says so while the page keeps
 * asking, with the way to start nit again (its app where there is one, else the command to run).
 * It goes away on its own once nit answers. In the review it takes Out of date's place.
 */
export function ConnectionBar() {
  const unreachable = useStore((s) => s.unreachable);
  if (!unreachable) return null;
  return (
    <output className="ml-auto flex h-8 shrink-0 items-center gap-2.5 rounded-card bg-surface pr-0.5 pl-2.5 whitespace-nowrap shadow-raised">
      <span className="flex items-center gap-2 text-body">
        <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-orange" />
        <span className="font-medium text-ink">nit isn't answering</span>
        <span className="text-ink-2 @max-2xl/pane:hidden">Trying again…</span>
      </span>
      <Start />
    </output>
  );
}

/**
 * Start nit, where its app is: "Starting nit…" after the press, and if it doesn't answer in a few
 * seconds, how to start it by hand, beside Start nit again. Elsewhere, the command to copy.
 */
function Start() {
  const connection = useService(IConnectionService);
  const clipboard = useService(IClipboardService);
  const starting = useEvent(connection.onDidChangeStarting, () => connection.starting);
  const copy = (
    <Button tone="ghost" onClick={() => clipboard.copy("nit", "the command")}>
      Copy <code className="font-mono">nit</code>
    </Button>
  );
  if (!connection.canStart) return copy;
  if (starting === "starting")
    return (
      <span className="flex h-7 items-center gap-1.5 pr-2.5 text-body text-ink-2">
        <Spinner />
        Starting nit…
      </span>
    );
  // A slow start (the browser asking to open the app, a cold launch) can still be pressed again.
  if (starting === "stuck")
    return (
      <>
        <span className="text-body text-ink-2">
          Run <code className="font-mono text-ink">nit</code> in a terminal
        </span>
        {copy}
        <Button tone="secondary" onClick={() => connection.start()}>
          Start nit
        </Button>
      </>
    );
  return (
    <Button tone="primary" onClick={() => connection.start()}>
      Start nit
    </Button>
  );
}
