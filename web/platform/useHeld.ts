import { useEffect, useState } from "react";
import { disposableTimeout } from "../base/async";

/**
 * `value`, or while it is null the last one that wasn't, for at most `ms`: what is on screen stays
 * through a short wait, and a long one is said. The caller tells the two apart by identity.
 */
export function useHeld<T>(value: T | null, ms: number): T | null {
  const [last, setLast] = useState(() => value);
  if (value !== null && value !== last) setLast(() => value);
  const [waited, setWaited] = useState(false);
  const isWaiting = value === null;
  useEffect(() => {
    if (!isWaiting) return setWaited(false);
    const wait = disposableTimeout(() => setWaited(true), ms);
    return () => wait.dispose();
  }, [isWaiting, ms]);
  return value ?? (waited ? null : last);
}
