import { retryEachFrame } from "../../base/async";
import type { ServiceAccessor } from "../../platform/instantiation";
import { ILayoutService, isFilesPanelShown } from "../../platform/layoutService";
import { INotificationService } from "../../platform/notificationService";
import { IPreferencesService } from "../../platform/preferencesService";
import { currentFileOf } from "../../platform/reviewService";
import { getState } from "../../platform/state";
import { isFileSetAside } from "../../platform/viewedService";
import { tree } from "./treeHandles";

/** Frames to wait for the reading order to draw a row, once the file list has opened. */
const ROW_FRAMES = 20;

/**
 * Shows the open file in the file list, as an editor's "select opened file" does: the list is
 * opened if it was closed, its filter cleared, the file's folders opened and its row brought to
 * the middle. A file the list doesn't hold is said so.
 */
export function revealOpenFile(services: ServiceAccessor) {
  const s = getState();
  const path = s.browse?.path ?? currentFileOf(s)?.name;
  if (!path) return;
  const name = path.split("/").pop();
  const notifications = services.get(INotificationService);
  if (!s.files.some((f) => f.name === path))
    return notifications.notify(`${name} isn't one of the changed files, so the file list doesn't have it.`);
  if (isFileSetAside(path, s))
    return notifications.notify(`${name} is set aside. The eye in the file list shows it again.`);
  const guided = s.prefs.guided && !!s.data?.guide;
  if (guided && !s.data?.guide?.some((c) => c.files.includes(path)))
    return notifications.notify(`${name} isn't in the reading order.`, {
      label: "Show the tree",
      run: () => services.get(IPreferencesService).updatePreferences({ guided: false }),
    });
  const wasOpen = isFilesPanelShown(s);
  services.get(ILayoutService).showPanel("files", true);
  if (!guided) {
    // A tree that just opened draws with every folder open and its file in view already.
    if (!wasOpen || tree.reveal?.(path)) return;
    return notifications.notify(`Couldn't find ${name} in the file list.`);
  }
  // The reading order has no folders to open: its row only needs to be in view, once it is drawn.
  retryEachFrame(() => {
    const row = document.querySelector(`aside [data-path="${CSS.escape(path)}"]`);
    row?.scrollIntoView({ block: "center" });
    return !!row;
  }, ROW_FRAMES);
}
