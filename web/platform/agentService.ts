import { Emitter, type Event } from "../base/event";
import { Disposable } from "../base/lifecycle";
import { type AnswerAt, afterLooking, answersOf, isWriting, newAnswers } from "./agentNews";
import type { api as Api } from "./api";
import type { IDraftsService } from "./draftsService";
import { createServiceId } from "./instantiation";
import type { ILicenseService } from "./licenseService";
import type { AgentEventHandler } from "./liveService";
import type { INotificationService } from "./notificationService";
import type { IReviewService } from "./reviewService";
import { sayAiNotStarted } from "./sayAiNotStarted";
import type { State } from "./state";
import type { IStore } from "./store";
import { type AgentEvent, type AgentRun, type Draft, SIGN_IN_ERROR } from "./types";

/** The store's fields this service owns (the agent's run, its live activity, its panel), and what it opens. */
export type AgentSlice = State;

/**
 * The agent pass that applies drafts: start it, follow its live stream, and when it ends reload
 * the review (the files changed) and say what it did. Claude's other jobs are the job service's.
 */
export interface IAgentService extends AgentEventHandler {
  /** Starts a pass that applies these drafts (all of them without `ids`). */
  apply(ids?: string[]): Promise<void>;
  /**
   * Stops what AI is doing: an agent pass, or a job (a co-review, an answer). Until it ends,
   * `stopping` names it, so its Stop button says so; a stop nit's server didn't take is said.
   */
  stop(): Promise<void>;
  /** The id of the pass or job a stop was asked for. It names one that ended until the next stop. */
  readonly stopping: string | null;
  readonly onDidChangeStopping: Event<void>;
  /** Puts back what the last pass changed; files you edited since are kept and named. */
  undo(): Promise<void>;
  /** Shows only what the last pass changed. */
  showChanges(): void;
  /**
   * Your coding agent's changes for these answers, or for all you haven't looked at yet. Looked
   * at, they are news no more.
   */
  showAnswers(answers?: AnswerAt[]): void;
  /** Brings the review up to what your coding agent changed now, though you are writing. */
  bringIn(): Promise<void>;
  /** You don't need to look at what your coding agent changed. */
  dismissNews(): void;
}

export const IAgentService = createServiceId<IAgentService>("agentService");

/** What the service asks of nit's server. */
export type AgentApi = Pick<typeof Api, "agent" | "applyAgent" | "stopAgent" | "undoAgent" | "desk">;

/** The agent's live activity is kept to its last lines. */
const MAX_ACTIVITY = 300;

/** What AI is doing now, a pass or a job, by its id. */
export const runningIdOf = (s: Pick<State, "agent" | "job">) =>
  s.agent?.state === "running" ? s.agent.id : s.job?.state === "running" ? s.job.id : null;

export class AgentService extends Disposable implements IAgentService {
  private _stopping: string | null = null;
  private readonly _onDidChangeStopping = new Emitter<void>();
  readonly onDidChangeStopping = this._onDidChangeStopping.event;
  private _bringing = 0;

  constructor(
    private readonly _state: IStore<AgentSlice>,
    private readonly _api: AgentApi,
    private readonly _notifications: INotificationService,
    private readonly _review: Pick<IReviewService, "loadReview" | "refreshFromCode">,
    private readonly _license: ILicenseService,
    private readonly _drafts: Pick<IDraftsService, "readyToPost">,
  ) {
    super();
    // An answer that came while you were writing: its changes come in once you're done.
    this._register(
      _state.onDidChange(() => {
        const s = _state.get();
        if (s.agentNews?.state === "waiting" && !isWriting(s)) void this.bringIn();
      }),
    );
  }

  // Handed to callbacks (a toast's button, a sign-in's retry), so they are fields, bound.
  readonly stop = async () => {
    const id = runningIdOf(this._state.get());
    if (!id || this._stopping === id) return;
    this._setStopping(id);
    try {
      await this._api.stopAgent();
    } catch {
      if (this._stopping === id) this._setStopping(null);
      this._notifications.error("Couldn't stop AI. It is still working.");
    }
  };
  get stopping() {
    return this._stopping;
  }
  readonly showChanges = () =>
    this._state.set({ view: "agent", changesOf: null, agentOpen: false, browse: null, peek: null });

  readonly showAnswers = (answers?: AnswerAt[]) => {
    const s = this._state.get();
    const looked = (answers ?? answersOf(s)).map(({ id, at }) => ({ id, at }));
    if (!looked.length) return;
    this._state.set({
      view: "agent",
      changesOf: looked,
      agentNews: afterLooking(s.agentNews, looked),
      browse: null,
      peek: null,
      searchOpen: false,
    });
  };

  readonly bringIn = async () => {
    const turn = ++this._bringing;
    this._setNewsState("loading");
    await this._review.refreshFromCode({ quiet: true });
    // Another answer came meanwhile: the review is still on its way to that one.
    if (turn === this._bringing) this._setNewsState("in");
  };

  readonly dismissNews = () => this._state.set({ agentNews: null });

  private _setNewsState(state: "loading" | "in") {
    this._state.set((s) => ({ agentNews: s.agentNews && { ...s.agentNews, state } }));
  }

  /** Your coding agent answered: what it changed is news, and comes in at once unless you are writing. */
  private _onAnswers(drafts: Draft[]) {
    const s = this._state.get();
    const answers = newAnswers(s.drafts, drafts);
    if (!answers.length) return;
    const known = s.agentNews?.answers ?? [];
    // Waiting is where it starts: the store's change brings it in when you aren't writing.
    this._state.set({ agentNews: { answers: [...known, ...answers], state: "waiting" } });
  }

  catchUp() {
    // Through the run handler, so a pass that ended while the connection was down still finishes here.
    void this._api.agent().then(
      ({ run }) => (run ? this._onRun(run) : this._state.set({ agent: null })),
      () => {},
    );
    // Your coding agent may have taken comments, or gone, while the connection was down.
    void this._api.desk().then(
      (desk) => this._state.set({ desk }),
      () => {},
    );
  }

  handleEvent(event: AgentEvent) {
    if (event.type === "run") return this._onRun(event.run);
    if (event.type === "desk") return this._state.set({ desk: { listening: event.listening, working: event.working } });
    if (event.type === "drafts") return this._onAnswers(event.drafts);
    if (event.type !== "tool" && event.type !== "text") return;
    const item =
      event.type === "tool"
        ? { kind: "tool" as const, tool: event.tool, target: event.target }
        : { kind: "text" as const, text: event.text };
    this._state.set((s) => ({ agentActivity: [...s.agentActivity, item].slice(-MAX_ACTIVITY) }));
  }

  async apply(ids?: string[]) {
    try {
      // The comments on screen, saved as they stand: nit applies those (or the ones named), not
      // whatever it still holds from before.
      const onScreen = await this._drafts.readyToPost();
      const { run } = await this._api.applyAgent(ids ?? onScreen);
      // The live stream may have brought this pass, and maybe its end, before the answer did.
      this._state.set((s) => ({
        ...(s.agent?.id === run.id ? {} : { agent: run, agentActivity: [] }),
        agentOpen: true,
        reviewOpen: false,
      }));
    } catch (error) {
      this._sayNotStarted(error, "Couldn't start AI.");
    }
  }

  async undo() {
    try {
      const result = await this._api.undoAgent();
      this._state.set({ view: "review" });
      await this._review.loadReview();
      this._notifications.info(
        result.kept.length
          ? `Undid ${result.restored.length} files; kept ${result.kept.join(", ")} (edited since)`
          : `Undid AI's changes to ${result.restored.length} ${result.restored.length === 1 ? "file" : "files"}`,
      );
    } catch (error) {
      this._notifications.error(error instanceof Error ? error.message : "Couldn't undo.");
    }
  }

  private _setStopping(id: string | null) {
    this._stopping = id;
    this._onDidChangeStopping.fire();
  }

  /** Claude needs signing in; `retry` reruns what failed once it is (ai/SignIn.tsx asks). */
  private _askToSignIn(retry: (() => void) | null) {
    this._state.set({ signIn: { retry } });
  }

  private _onRun(run: AgentRun) {
    const previous = this._state.get().agent;
    const isNew = previous?.id !== run.id;
    this._state.set((s) => ({ agent: run, agentActivity: isNew ? [] : s.agentActivity }));
    if (previous?.id === run.id && previous.state === "running" && run.state !== "running") void this._runFinished(run);
  }

  private async _runFinished(run: AgentRun) {
    await this._review.loadReview(); // the agent's edits are in the review's diff now
    if (run.error === SIGN_IN_ERROR) return this._askToSignIn(() => void this.apply(run.drafts));
    if (run.state === "failed")
      return this._notifications.error(run.error ? `AI couldn't finish: ${run.error}` : "AI couldn't finish.");
    if (run.state === "stopped")
      return this._notifications.info("Stopped. What AI changed so far is kept; undo puts it back.");
    const done = run.outcomes.filter((o) => o.status === "done").length;
    const files = run.files.length;
    this._notifications.notify(
      `AI applied ${done} of ${run.drafts.length} comments · ${files} ${files === 1 ? "file" : "files"} changed`,
      files ? { label: "Show changes", run: this.showChanges } : undefined,
    );
  }

  private _sayNotStarted(error: unknown, fallback: string) {
    sayAiNotStarted(error, fallback, this._notifications, this._license);
  }
}
