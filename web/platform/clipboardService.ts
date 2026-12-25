import { createServiceId } from "./instantiation";
import type { INotificationService } from "./notificationService";

/** Copying text, and saying so. */
export interface IClipboardService {
  /** Copies `text` and says "Copied `what`" in a toast, or that it couldn't: for a menu, which closes. */
  copy(text: string, what: string): void;
  /** Copies `text` and says nothing: for a button that shows it copied itself. False if it couldn't. */
  write(text: string): Promise<boolean>;
}

export const IClipboardService = createServiceId<IClipboardService>("clipboardService");

/** What the service needs from the browser, so a test can give its own. */
export type ClipboardEnvironment = {
  writeText(text: string): Promise<void>;
  /** The older way to copy, for embedded browsers that refuse clipboard-write permission. */
  copyByCommand(text: string): boolean;
};

export const browserClipboardEnvironment = (): ClipboardEnvironment => ({
  writeText: (text) => navigator.clipboard.writeText(text),
  copyByCommand: (text) => {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.cssText = "position:fixed;opacity:0;pointer-events:none";
    document.body.append(area);
    area.select();
    const isCopied = document.execCommand("copy");
    area.remove();
    return isCopied;
  },
});

export class ClipboardService implements IClipboardService {
  constructor(
    private readonly _notifications: INotificationService,
    private readonly _environment: ClipboardEnvironment,
  ) {}

  copy(text: string, what: string) {
    void this.write(text).then((isCopied) =>
      isCopied
        ? this._notifications.info(`Copied ${what}`)
        : this._notifications.error("Couldn't copy to the clipboard."),
    );
  }

  write(text: string) {
    return this._environment.writeText(text).then(
      () => true,
      () => this._environment.copyByCommand(text),
    );
  }
}
