import type { IDisposable } from "../base/lifecycle";

/**
 * How services find each other. A service is a class behind an interface; its identifier has the
 * interface's name, so `INotificationService` is both the type and what `useService` is given.
 * Services are made once, in order, by `web/app/services.ts`, and each is handed the ones it uses
 * in its constructor: nothing here decides an order or makes anything.
 */
export type ServiceIdentifier<T> = { readonly id: string; readonly _serviceType?: T };

export const createServiceId = <T>(id: string): ServiceIdentifier<T> => ({ id });

/** What an action or a settings row is handed to reach the services it uses. */
export type ServiceAccessor = Pick<ServiceCollection, "get">;

/** The services of one page, by identifier. Disposing it disposes each, newest first. */
export class ServiceCollection implements IDisposable {
  private readonly _servicesById = new Map<string, unknown>();

  set<T>(id: ServiceIdentifier<T>, service: T): T {
    this._servicesById.set(id.id, service);
    return service;
  }

  get<T>(id: ServiceIdentifier<T>): T {
    if (!this._servicesById.has(id.id)) throw new Error(`No ${id.id}: web/app/services.ts makes every service.`);
    return this._servicesById.get(id.id) as T;
  }

  dispose() {
    for (const service of [...this._servicesById.values()].reverse()) (service as Partial<IDisposable>).dispose?.();
    this._servicesById.clear();
  }
}
