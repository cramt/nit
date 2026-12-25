import { expect, test } from "bun:test";
import type { AboutNit } from "./api";
import { LoginOfferService } from "./loginOfferService";
import { NotificationService, type ToastManager } from "./notificationService";

type Added = { title: string; onClose?: () => void; actionProps?: { onClick: () => void } };

function setUp(offerLogin: boolean) {
  const toasts: Added[] = [];
  const asked: string[] = [];
  const manager = {
    add: (t: Added) => {
      toasts.push(t);
      return "";
    },
    close: () => toasts[0]?.onClose?.(),
  } as unknown as ToastManager;
  const offers = new LoginOfferService(new NotificationService(manager), {
    about: async () => ({ offerLogin }) as AboutNit,
    setLoginService: async (on) => void asked.push(`login ${on}`),
    declineLogin: async () => void asked.push("declined"),
  });
  return { offers, toasts, asked };
}

test("offered once, and only when the server says to", async () => {
  const no = setUp(false);
  await no.offers.offer();
  expect(no.toasts).toEqual([]);
  const yes = setUp(true);
  await yes.offers.offer();
  await yes.offers.offer();
  expect(yes.toasts.map((t) => t.title)).toEqual(["Start nit when you log in?"]);
});

test("taking it turns it on and isn't a no as well; dismissing it says no", async () => {
  const taken = setUp(true);
  await taken.offers.offer();
  taken.toasts[0].actionProps?.onClick();
  expect(taken.asked).toEqual(["login true"]);
  const dismissed = setUp(true);
  await dismissed.offers.offer();
  dismissed.toasts[0].onClose?.();
  expect(dismissed.asked).toEqual(["declined"]);
});
