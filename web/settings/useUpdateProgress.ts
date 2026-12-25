import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { updateStatusQuery } from "../platform/query";
import { useStore } from "../platform/state";
import { IUpdateService } from "../platform/updateService";
import { useService } from "../platform/useService";

/** While nit updates, asks how it goes: a page with no live connection hears of it no other way. */
export function useUpdateProgress() {
  const updates = useService(IUpdateService);
  const updating = useStore((s) => s.updating !== null);
  const { data, dataUpdatedAt } = useQuery({ ...updateStatusQuery, enabled: updating });
  // Each answer counts, the same as the last or not: one that came too early to be believed is
  // believed when it is said again.
  // biome-ignore lint/correctness/useExhaustiveDependencies: dataUpdatedAt is when it answered
  useEffect(() => {
    if (data) updates.applyStatus(data);
  }, [data, dataUpdatedAt, updates]);
}
