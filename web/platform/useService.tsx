import { createContext, type ReactNode, use, useSyncExternalStore } from "react";
import type { Event } from "../base/event";
import type { ServiceAccessor, ServiceCollection, ServiceIdentifier } from "./instantiation";

const ServicesContext = createContext<ServiceCollection | null>(null);

/** Gives the page's services to every component under it (a test can give fakes instead). */
export function ServicesProvider({ services, children }: { services: ServiceCollection; children: ReactNode }) {
  return <ServicesContext value={services}>{children}</ServicesContext>;
}

/** The service with this identifier. */
export function useService<T>(id: ServiceIdentifier<T>): T {
  const services = use(ServicesContext);
  if (!services) throw new Error("useService needs a ServicesProvider above it.");
  return services.get(id);
}

/** All of them, for what is handed an accessor (an action, a settings row). */
export function useServices(): ServiceAccessor {
  const services = use(ServicesContext);
  if (!services) throw new Error("useServices needs a ServicesProvider above it.");
  return services;
}

/**
 * Reads a service the same way everywhere: `read` again whenever `event` fires. `read` must
 * return the same value while nothing changed (a field, not a new object).
 */
export function useEvent<T>(event: Event<unknown>, read: () => T): T {
  const subscribe = (onChange: () => void) => {
    const subscription = event(onChange);
    return () => subscription.dispose();
  };
  return useSyncExternalStore(subscribe, read);
}
