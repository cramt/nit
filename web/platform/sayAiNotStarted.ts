import { Locked } from "./api";
import type { ILicenseService } from "./licenseService";
import type { INotificationService } from "./notificationService";

/**
 * An AI pass or job that didn't start. Locked (this nit is Community) says why, with a way to nit
 * Pro, rather than an error; anything else is an error.
 */
export function sayAiNotStarted(
  error: unknown,
  fallback: string,
  notifications: INotificationService,
  license: Pick<ILicenseService, "loadLicense" | "openProSettings">,
) {
  if (error instanceof Locked) {
    void license.loadLicense();
    return notifications.notify(error.message, { label: "nit Pro", run: () => license.openProSettings() });
  }
  notifications.error(error instanceof Error ? error.message : fallback);
}
