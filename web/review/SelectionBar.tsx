import { available } from "../commands/actions";
import { IActionRegistry } from "../platform/actionRegistry";
import { isAiLockedIn } from "../platform/licenseService";
import { useStore } from "../platform/state";
import { useService, useServices } from "../platform/useService";
import { Tooltip } from "../ui/Tooltip";

/** What the bar offers, in order: an action's id and its word here. */
const ACTIONS = [
  { id: "comment", word: "Comment" },
  { id: "suggest", word: "Suggest" },
  { id: "ask", word: "Ask AI" },
] as const;

/**
 * With more than one line selected, a bar at the foot of the diff
 * says how many and offers what to do with them. Each is the palette's action, with its key.
 */
export function SelectionBar() {
  const services = useServices();
  const registry = useService(IActionRegistry);
  const lines = useStore((s) => {
    if (!s.anchor || !s.cursor || s.editing || s.asking || s.suggesting) return 0;
    if (s.anchor.side !== s.cursor.side) return 2;
    return Math.abs(s.cursor.line - s.anchor.line) + 1;
  });
  const locked = useStore(isAiLockedIn);
  if (lines < 2) return null;
  const actions = ACTIONS.flatMap(({ id, word }) => {
    const action = registry.actions.find((a) => a.id === id);
    return action && available(action, services) ? [{ action, word }] : [];
  });
  if (!actions.length) return null;
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-4 z-20 flex justify-center">
      <div className="pop pointer-events-auto flex h-9 items-center gap-0.5 rounded-full bg-overlay py-1 pr-1 pl-3.5 shadow-pop">
        <span className="mr-1.5 text-caption text-ink-3 tabular-nums">{lines} lines</span>
        {actions.map(({ action, word }) => (
          <Tooltip key={action.id} label={action.label} keys={action.keys[0]} side="top">
            <button
              type="button"
              onClick={() => action.run(services)}
              className="flex h-7 items-center gap-1.5 rounded-full px-2.5 text-caption font-medium text-ink-2 transition-colors hover:bg-hover hover:text-ink active:scale-97 [&_svg]:size-3.5"
            >
              {action.icon}
              {word}
              {action.id === "ask" && locked ? <span className="text-ink-3">· Pro</span> : null}
            </button>
          </Tooltip>
        ))}
      </div>
    </div>
  );
}
