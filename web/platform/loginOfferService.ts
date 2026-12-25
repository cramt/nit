import type { AboutNit } from "./api";
import { createServiceId } from "./instantiation";
import type { INotificationService, ToastLook } from "./notificationService";

/** Offers to start nit at login, once: the server keeps whether it was answered (`daemon/update.rs`). */
export interface ILoginOfferService {
  /** Offers it, if the server says to and this page hasn't. */
  offer(about?: AboutNit): Promise<void>;
}

export const ILoginOfferService = createServiceId<ILoginOfferService>("loginOfferService");

const TOAST_ID = "nit-login";

export class LoginOfferService implements ILoginOfferService {
  private _hasOffered = false;

  constructor(
    private readonly _notifications: INotificationService,
    private readonly _api: {
      about(): Promise<AboutNit>;
      setLoginService(on: boolean): Promise<unknown>;
      declineLogin(): Promise<unknown>;
    },
  ) {}

  async offer(known?: AboutNit) {
    const about = known ?? (await this._api.about().catch(() => null));
    if (!about?.offerLogin || this._hasOffered) return;
    this._hasOffered = true;
    let isAnswered = false;
    this._notifications.toastManager.add({
      id: TOAST_ID,
      title: "Start nit when you log in?",
      timeout: 0,
      data: { kind: "question" } satisfies ToastLook,
      actionProps: {
        children: "Start at login",
        onClick: () => {
          isAnswered = true;
          this._notifications.toastManager.close(TOAST_ID);
          this._api.setLoginService(true).then(
            () => this._notifications.info("nit starts when you log in"),
            (e: Error) => this._notifications.error(e.message),
          );
        },
      },
      // Dismissed: not asked again. Settings has the switch.
      onClose: () => {
        if (!isAnswered) void this._api.declineLogin().catch(() => {});
      },
    });
  }
}
