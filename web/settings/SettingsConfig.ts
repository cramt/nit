import { useQuery } from "@tanstack/react-query";
import { api, type ConfigSetting } from "../platform/api";
import { queryClient } from "../platform/query";

/**
 * `~/.config/nit/config.toml` as the server lists it for Settings: the file, what is wrong in it,
 * and every setting by its key with its default, whether it is changed, and its own problem
 * (crates/nit/src/app/conf.rs `listing`). A nit without the route answers nothing, and Settings
 * then compares with the page's own defaults.
 */
type Listing = Awaited<ReturnType<typeof api.configListing>>;

const KEY = ["config"] as const;

export function useConfig() {
  return useQuery({ queryKey: KEY, queryFn: api.configListing, retry: false, staleTime: 0 }).data;
}

/** One setting's entry, by its key in the file. */
export function useEntry(key: string | undefined): ConfigSetting | undefined {
  const config = useConfig();
  return key ? config?.entries.find((e) => e.key === key) : undefined;
}

/** The file changed (a setting was saved, or reset): ask again. */
export const refreshConfig = () => void queryClient.invalidateQueries({ queryKey: KEY });

/** Takes a setting's key out of the file, so its default applies; the server sends the page the new value. */
export async function resetKey(key: string) {
  const entry = await api.setConfig(key, null);
  queryClient.setQueryData<Listing>(KEY, (c) =>
    c ? { ...c, entries: c.entries.map((e) => (e.key === key ? { ...e, ...entry } : e)) } : c,
  );
}
