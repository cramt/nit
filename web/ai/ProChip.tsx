import { ILicenseService, isAiLockedIn } from "../platform/licenseService";
import { useStore } from "../platform/state";
import { useService } from "../platform/useService";
import { Chip } from "../ui/Chip";

/**
 * "Pro", beside the name of an AI feature while this nit is Community. The feature stays where it
 * is for anyone to find; using it opens nit Pro in Settings, which shows what it does.
 */
export function ProChip({ onAccent = false }: { onAccent?: boolean }) {
  return useStore(isAiLockedIn) ? (
    <Chip tone="accent" className={onAccent ? "bg-on-accent/20! text-on-accent!" : ""}>
      Pro
    </Chip>
  ) : null;
}

/**
 * Runs an AI feature; while this nit is Community, opens nit Pro in Settings instead, as its command does.
 * It returns what `run` returns: a button handed the request's promise shows it under way.
 */
export function useProGate() {
  const license = useService(ILicenseService);
  return <T,>(run: () => T): T | undefined => {
    if (!license.isAiLocked) return run();
    license.openProSettings();
    return undefined;
  };
}
