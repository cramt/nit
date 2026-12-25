import { toDisposable } from "../base/lifecycle";

/** An answer as the server sends it over the live connection (`server/live.rs`). */
export type Answer = { type: "answer"; ask: number; status: number; body: unknown };

type Waiting = {
  settle: (answer: { status: number; body: unknown }) => void;
  /** Nothing will answer it any more: it is asked another way. */
  giveUp: () => void;
};

/**
 * What the page asks about its review, over its live connection. A browser sends six requests at
 * once to one address, shared by every tab: a few slow ones held up each file opened after them.
 * Here any number are answered side by side, each as soon as it is ready, and one that isn't
 * wanted any more is dropped by the server too. While there is no connection, `ask` is null and
 * the question goes as a request.
 */
export class Questions {
  private _send: ((said: { ask: number; get: string } | { drop: number }) => void) | null = null;
  private _lastId = 0;
  private readonly _waiting = new Map<number, Waiting>();

  /** The connection is up: questions go over it until the result is disposed (it closed). */
  connect(send: NonNullable<Questions["_send"]>) {
    this._send = send;
    return toDisposable(() => {
      if (this._send !== send) return;
      this._send = null;
      const unanswered = [...this._waiting.values()];
      this._waiting.clear();
      for (const { giveUp } of unanswered) giveUp();
    });
  }

  receive({ ask, status, body }: Answer) {
    const waiting = this._waiting.get(ask);
    this._waiting.delete(ask);
    waiting?.settle({ status, body });
  }

  /** The answer to a GET of `path`; null when the connection is down or went down before it came. */
  ask(path: string, signal?: AbortSignal): Promise<{ status: number; body: unknown } | null> {
    const send = this._send;
    if (!send) return Promise.resolve(null);
    if (signal?.aborted) return Promise.reject(signal.reason);
    const id = ++this._lastId;
    return new Promise((resolve, reject) => {
      const drop = () => {
        if (!this._waiting.delete(id)) return;
        this._send?.({ drop: id });
        reject(signal?.reason);
      };
      const end = () => signal?.removeEventListener("abort", drop);
      this._waiting.set(id, {
        settle: (answer) => {
          end();
          resolve(answer);
        },
        giveUp: () => {
          end();
          resolve(null);
        },
      });
      signal?.addEventListener("abort", drop, { once: true });
      send({ ask: id, get: path });
    });
  }
}

/** This page's: `api.ts` asks over it, and the live service connects it. */
export const questions = new Questions();
