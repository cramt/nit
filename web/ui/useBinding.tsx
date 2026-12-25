import { createContext, type ReactNode, use } from "react";

/**
 * Which key a hint shows for an action's default key: yours if you bound another, none if you
 * unbound it. The keybinding service answers (platform/keybindingService.ts); a page without it,
 * or a test, shows keys as written.
 */
type BindingResolver = (k: string) => string | undefined;

/** The resolver, and the keys it answers for: new keys are a new value, so every hint draws again. */
const BindingContext = createContext<{ resolve: BindingResolver; keys: unknown }>({ resolve: (k) => k, keys: null });

export function BindingProvider({
  resolve,
  keys,
  children,
}: {
  resolve: BindingResolver;
  keys: unknown;
  children: ReactNode;
}) {
  return <BindingContext value={{ resolve, keys }}>{children}</BindingContext>;
}

/** The key a hint shows when it is written with an action's default key ("f", "Mod+\\"). */
export function useBinding(k: string | undefined): string | undefined {
  const { resolve } = use(BindingContext);
  return k ? resolve(k) : k;
}
