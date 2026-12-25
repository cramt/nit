import { lazy, Suspense, useState } from "react";
import { setState, useStore } from "../platform/state";
import { IconButton } from "../ui/IconButton";
import { Settings as SettingsIcon } from "../ui/icons";

/** Settings' code, fetched the first time it opens: a review that never opens it never loads it. */
const Dialog = lazy(() => import("./Settings").then((m) => ({ default: m.SettingsDialog })));

/** The gear in the sidebar footer; ⌘, works from anywhere. */
export function SettingsButton() {
  return (
    <IconButton label="Settings" keys="Mod+," side="top" onClick={() => setState({ settingsOpen: true })}>
      <SettingsIcon />
    </IconButton>
  );
}

/** Settings over a review, loaded as it first opens and kept from then on. */
export function SettingsDialog() {
  const open = useStore((s) => s.settingsOpen);
  const [wanted, setWanted] = useState(open);
  if (open && !wanted) setWanted(true);
  return wanted ? (
    <Suspense fallback={null}>
      <Dialog />
    </Suspense>
  ) : null;
}
