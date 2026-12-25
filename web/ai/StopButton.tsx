import { IAgentService, runningIdOf } from "../platform/agentService";
import { useStore } from "../platform/state";
import { useEvent, useService } from "../platform/useService";
import { Button } from "../ui/Button";

/** Whether a stop was asked for what AI is doing now. */
export function useStopping() {
  const agentService = useService(IAgentService);
  const running = useStore(runningIdOf);
  const stopping = useEvent(agentService.onDidChangeStopping, () => agentService.stopping);
  return !!running && stopping === running;
}

/** Stops what AI is doing; once asked, it says "Stopping…" until that has ended. */
export function StopButton({ tone, size }: { tone: "secondary" | "ghost"; size?: "md" | "sm" }) {
  const agentService = useService(IAgentService);
  const stopping = useStopping();
  return (
    <Button tone={tone} size={size} disabled={stopping} onClick={agentService.stop}>
      {stopping ? "Stopping…" : "Stop"}
    </Button>
  );
}
