import type { AsyncStorage } from "@tanstack/query-persist-client-core";

/**
 * A key-value store in IndexedDB, in the shape TanStack Query's persister reads and writes.
 * Where IndexedDB can't be used (a private window, a test) nothing is kept and nothing fails.
 */
export function idbStorage(database: string, store: string): AsyncStorage {
  let opening: Promise<IDBDatabase> | undefined;
  const open = () => {
    opening ??= new Promise<IDBDatabase>((resolve, reject) => {
      const req = indexedDB.open(database, 1);
      req.onupgradeneeded = () => req.result.createObjectStore(store);
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
    return opening;
  };
  const run = async <T>(mode: IDBTransactionMode, ask: (s: IDBObjectStore) => IDBRequest, none: T): Promise<T> => {
    try {
      const req = ask((await open()).transaction(store, mode).objectStore(store));
      return await new Promise<T>((resolve, reject) => {
        req.onsuccess = () => resolve(req.result as T);
        req.onerror = () => reject(req.error);
      });
    } catch {
      return none;
    }
  };
  return {
    getItem: (key) => run<string | undefined>("readonly", (s) => s.get(key), undefined),
    setItem: (key, value) => run<unknown>("readwrite", (s) => s.put(value, key), undefined),
    removeItem: async (key) => void (await run<undefined>("readwrite", (s) => s.delete(key), undefined)),
    entries: async () => {
      const [keys, values] = await Promise.all([
        run<IDBValidKey[]>("readonly", (s) => s.getAllKeys(), []),
        run<string[]>("readonly", (s) => s.getAll(), []),
      ]);
      return keys.map((k, i) => [String(k), values[i]] as [string, string]);
    },
  };
}
