import type { QueryClient } from "@tanstack/react-query";
import { disposableTimeout } from "../base/async";
import { onDom } from "../base/event";
import { Disposable, type IDisposable, MutableDisposable, toDisposable } from "../base/lifecycle";
import { showInBrowser } from "./browserNotifications";
import type { IConnectionService } from "./connectionService";
import type { IDraftsService } from "./draftsService";
import type { IGitHubService } from "./gitHubService";
import { createServiceId } from "./instantiation";
import { afterChange } from "./live";
import type { IPreferencesService } from "./preferencesService";
import type { Answer, Questions } from "./questions";
import type { State } from "./state";
import type { IStore } from "./store";
import type { IThemeService } from "./themeService";
import type { AgentEvent } from "./types";
import type { IUpdateService } from "./updateService";
import type { IViewedService } from "./viewedService";

/** The store's field this service owns: what changed underneath the review since it loaded. */
export type LiveSlice = Pick<State, "stale" | "data">;

/**
 * The page's live connection to its nit (one WebSocket): settings saved elsewhere, updates, the
 * pull request, the code changing underneath, and the agent's events. It reconnects on its own.
 */
export interface ILiveService {
  /** Opens the connection; disposing the result closes it for good. */
  connect(): IDisposable;
}

export const ILiveService = createServiceId<ILiveService>("liveService");

/** The agent's side of the stream, which isn't a service yet (ai/agent.ts). */
export type AgentEventHandler = {
  /** The connection is (back) up: pick the run's state up again, so nothing said while away is missed. */
  catchUp(): void;
  handleEvent(event: AgentEvent): void;
};

/** What the service needs from the browser, so a test can give its own. */
export type LiveEnvironment = {
  openSocket(): Pick<WebSocket, "send" | "close" | "readyState"> &
    Partial<Pick<WebSocket, "onopen" | "onmessage" | "onclose">>;
  /** Where visibility changes are heard (the document), and whether the page is hidden now. */
  visibility: EventTarget & { readonly hidden: boolean };
};

export const browserLiveEnvironment = (url: string): LiveEnvironment => ({
  openSocket: () => new WebSocket(url),
  visibility: document,
});

const FIRST_RETRY_MS = 500;
const MAX_RETRY_MS = 5000;
const SOCKET_OPEN = 1;

export class LiveService extends Disposable implements ILiveService {
  constructor(
    private readonly _state: IStore<LiveSlice>,
    private readonly _themes: Pick<IThemeService, "applySharedTheme">,
    private readonly _preferences: Pick<IPreferencesService, "applySharedPreferences">,
    private readonly _updates: IUpdateService,
    private readonly _gitHub: Pick<IGitHubService, "applyLiveUpdate">,
    private readonly _queryClient: Pick<QueryClient, "invalidateQueries">,
    private readonly _agent: AgentEventHandler,
    private readonly _environment: LiveEnvironment,
    private readonly _viewed?: Pick<IViewedService, "applyMarks" | "sayRefused">,
    private readonly _connection?: Pick<IConnectionService, "lost">,
    private readonly _drafts?: Pick<IDraftsService, "addArrived" | "tellWriting">,
    private readonly _questions?: Pick<Questions, "connect" | "receive">,
  ) {
    super();
  }

  connect(): IDisposable {
    const connection = new MutableDisposable();
    const retry = new MutableDisposable();
    const asking = new MutableDisposable();
    const writing = new MutableDisposable();
    let socket: ReturnType<LiveEnvironment["openSocket"]> | null = null;
    let retryMs = FIRST_RETRY_MS;
    let isClosed = false;
    // nit watches the pull request and the working tree only while a page of the review is seen.
    const sayVisible = () => {
      if (socket?.readyState === SOCKET_OPEN)
        socket.send(JSON.stringify({ visible: !this._environment.visibility.hidden }));
    };
    const open = () => {
      socket = this._environment.openSocket();
      socket.onopen = () => {
        retryMs = FIRST_RETRY_MS;
        const opened = socket;
        asking.value = this._questions?.connect((said) => opened?.send(JSON.stringify(said)));
        writing.value = this._drafts?.tellWriting((ids) => opened?.send(JSON.stringify({ writing: ids })));
        sayVisible();
        this._agent.catchUp();
      };
      socket.onmessage = (message) => {
        const said = JSON.parse(message.data as string) as AgentEvent | Answer;
        if (said.type === "answer") this._questions?.receive(said);
        else this._handleEvent(said);
      };
      socket.onclose = () => {
        asking.clear();
        writing.clear();
        if (isClosed) return;
        this._connection?.lost();
        // nit restarting, or the laptop waking: try again, backing off.
        retry.value = disposableTimeout(open, retryMs);
        retryMs = Math.min(retryMs * 2, MAX_RETRY_MS);
      };
    };
    connection.value = onDom(this._environment.visibility, "visibilitychange", sayVisible);
    open();
    return this._register(
      toDisposable(() => {
        isClosed = true;
        retry.dispose();
        asking.dispose();
        writing.dispose();
        connection.dispose();
        socket?.close();
      }),
    );
  }

  private _handleEvent(event: AgentEvent) {
    // Settings saved in another tab or another repo's nit (they're shared by every nit).
    if (event.type === "settings") {
      this._themes.applySharedTheme(event.theme);
      return this._preferences.applySharedPreferences(event.prefs);
    }
    // The file changed (an edit by hand, a problem in it): whatever lists it reads it again.
    if (event.type === "config") return void this._queryClient.invalidateQueries({ queryKey: ["config"] });
    if (event.type === "hello") return this._updates.handleHello(event.build);
    if (event.type === "update") return this._updates.handleUpdateFound(event);
    if (event.type === "update-progress") return this._updates.handleProgress(event);
    if (event.type === "update-failed") return this._updates.handleFailure(event.reason);
    if (event.type === "notify") return showInBrowser(event);
    // What changed underneath the review: a marker for the code, the conversation in place.
    if (event.type === "stale") {
      const { type: _, ...change } = event;
      return this._state.set((s) => ({ stale: afterChange(s.stale, change, s.data?.seen ?? null) }));
    }
    if (event.type === "github") return this._gitHub.applyLiveUpdate(event.github);
    if (event.type === "viewed") return this._viewed?.applyMarks(event.paths, event.viewed);
    if (event.type === "viewed-refused") return this._viewed?.sayRefused(event.reason);
    if (event.type === "drafts") {
      this._agent.handleEvent(event); // first: it tells the new answers from those the page has
      return this._drafts?.addArrived(event.drafts);
    }
    this._agent.handleEvent(event);
  }
}
