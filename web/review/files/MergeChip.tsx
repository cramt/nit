import { Menu } from "@base-ui/react/menu";
import { api } from "../../platform/api";
import { INavigationService } from "../../platform/navigationService";
import { INotificationService } from "../../platform/notificationService";
import { conflictsQuery, queryClient, useConflicts, useMergeCheck } from "../../platform/query";
import { getState } from "../../platform/state";
import { useService } from "../../platform/useService";
import { GitMerge } from "../../ui/icons";
import { POPUP } from "../../ui/Menu";
import { Tooltip } from "../../ui/Tooltip";
import { openConflicts } from "../conflicts/session";

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
const ROW =
  "flex h-7 cursor-default items-center gap-2 rounded-chip px-2 text-body text-ink-2 outline-none select-none data-highlighted:bg-selected data-highlighted:text-ink";
const HEADING = "px-2 pt-1.5 pb-1 text-caption text-ink-3";

/**
 * What merging the base in would do, before anyone merges: the files that would conflict, and
 * the new lines that name something the base removed or changed. Absent when there is neither.
 */
export function MergeChip() {
  const navigation = useService(INavigationService);
  const notifications = useService(INotificationService);
  const merge = useMergeCheck();
  // The merge itself, started here and stopped before its commit: the conflict view takes it from there.
  const startMerge = async () => {
    try {
      await api.startMerge();
      await queryClient.fetchQuery({ ...conflictsQuery, staleTime: 0 });
      openConflicts();
    } catch (error) {
      notifications.error(error instanceof Error ? error.message : "Couldn't start the merge.");
    }
  };
  const stopped = useConflicts();
  // A merge that already stopped on conflicts comes first: it is what there is to do.
  if (stopped?.operation) {
    const left = stopped.files.filter((f) => !f.resolved).length;
    const label = left ? `${plural(left, "file")} in conflict. Resolve` : "Conflicts resolved. Open";
    return (
      <Tooltip label={label}>
        <button
          type="button"
          aria-label={label}
          onClick={() => openConflicts()}
          className={`flex h-5 shrink-0 items-center gap-1 rounded-chip px-1.5 text-micro font-medium tabular-nums transition active:scale-97 ${
            left ? "bg-red-tint text-red-ink" : "bg-green-tint text-green-ink"
          }`}
        >
          <GitMerge width={12} height={12} />
          {left || ""}
        </button>
      </Tooltip>
    );
  }
  const conflicts = merge?.conflicts ?? [];
  const breaks = merge?.breaks?.symbols ?? [];
  if (!merge || !(conflicts.length || breaks.length)) return null;
  const index = (path: string) => getState().files.findIndex((f) => f.name === path);
  // A file the review doesn't list opens on its own.
  const open = (path: string) =>
    index(path) === -1 ? navigation.openLocation({ path, line: 1 }) : navigation.goToFile(index(path));
  const label = [
    conflicts.length ? `${plural(conflicts.length, "file")} would conflict` : "",
    breaks.length ? `${plural(breaks.length, "name")} may break` : "",
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <Menu.Root>
      <Tooltip label={`Merging ${merge.base}: ${label}`}>
        <Menu.Trigger
          aria-label={`Merging ${merge.base}: ${label}`}
          className={`flex h-5 shrink-0 items-center gap-1 rounded-chip px-1.5 text-micro font-medium tabular-nums transition active:scale-97 ${
            conflicts.length ? "bg-red-tint text-red-ink" : "bg-orange-tint text-orange-ink"
          }`}
        >
          <GitMerge width={12} height={12} />
          {conflicts.length || breaks.length}
        </Menu.Trigger>
      </Tooltip>
      <Menu.Portal>
        <Menu.Positioner className="z-50 outline-none" sideOffset={4} align="start">
          <Menu.Popup className={`${POPUP} max-h-[60vh] max-w-[420px] min-w-[260px] overflow-y-auto p-1`}>
            {conflicts.length ? (
              <>
                <Menu.Item className={`${ROW} text-ink`} onClick={() => void startMerge()}>
                  <GitMerge width={14} height={14} />
                  <span className="min-w-0 flex-1 truncate">Merge {merge.base} and resolve here</span>
                </Menu.Item>
                <div className={HEADING}>
                  Would conflict with {merge.base} ({plural(merge.behind, "new commit")})
                </div>
                {conflicts.map((c) => (
                  <Menu.Item key={c.path} className={ROW} onClick={() => open(c.path)}>
                    <span className="min-w-0 flex-1 truncate font-mono text-caption" title={c.path}>
                      {c.path}
                    </span>
                    <span className="shrink-0 text-micro text-red tabular-nums">{c.regions || ""}</span>
                  </Menu.Item>
                ))}
              </>
            ) : null}
            {breaks.length ? (
              <>
                <div className={HEADING}>May break after merging: {merge.base} changed these</div>
                {breaks.map((b) => {
                  const at = b.places[0];
                  return (
                    <Menu.Item
                      key={`${b.path}:${b.name}`}
                      className={ROW}
                      onClick={() => at && navigation.openLocation({ path: at.path, line: at.line })}
                    >
                      <span className={`shrink-0 font-mono text-caption ${b.removed ? "text-red line-through" : ""}`}>
                        {b.name}
                      </span>
                      <span className="min-w-0 flex-1 truncate text-right font-mono text-micro text-ink-3">
                        {at ? `${at.path.split("/").pop()}:${at.line}` : ""}
                        {b.uses > 1 ? ` +${b.uses - 1}` : ""}
                      </span>
                    </Menu.Item>
                  );
                })}
              </>
            ) : null}
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}
