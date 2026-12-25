import type { api as Api } from "./api";
import type { IDraftsService } from "./draftsService";
import { isWaiting, orderFindings } from "./draftsService";
import { createServiceId } from "./instantiation";
import { isFilesPanelShown } from "./layoutService";
import type { ILicenseService } from "./licenseService";
import type { AgentEventHandler } from "./liveService";
import { type INavigationService, NO_PANEL } from "./navigationService";
import type { INotificationService } from "./notificationService";
import type { IPreferencesService } from "./preferencesService";
import { currentFileOf, type IReviewService } from "./reviewService";
import { sayAiNotStarted } from "./sayAiNotStarted";
import type { State } from "./state";
import type { IStore } from "./store";
import {
  type AgentEvent,
  type AskThread,
  CODEX_KEY_ERROR,
  CODEX_SIGN_IN_ERROR,
  type Draft,
  GITHUB_SIGN_IN_ERROR,
  type Job,
  type Lens,
  SIGN_IN_ERROR,
} from "./types";

/**
 * Claude's jobs: the co-review of the whole diff, the reading guide, and questions about lines,
 * each followed on the live stream until it ends.
 */
export interface IJobService extends AgentEventHandler {
  /** Claude arranges the files into chapters, in the order to read them. */
  guide(): Promise<void>;
  /**
   * Claude reads the review threads of recently merged pull requests and adds the problems raised
   * in more than one to REVIEW.md, a change in the diff to keep or not.
   */
  learn(): Promise<void>;
  /** Claude reviews the whole diff, with a focus; what survives nit's checks arrives as proposed comments. */
  coreview(lens?: Lens, scope?: "new" | "all"): Promise<void>;
  /**
   * Reopens a conversation from earlier in the review, at its lines: on the old side for removed
   * lines (found by the file's old name, in case it was renamed).
   */
  reopen(thread: AskThread): void;
  /** Opens the ask box on the selected lines (or the cursor's line). */
  startAsk(): void;
  /** Sends the question; a follow-up continues the same conversation. */
  ask(question: string, lines?: State["asking"]): Promise<void>;
  /** Turns an answer into your draft comment on the same lines, open to edit. */
  commentFromAnswer(answer: string): void;
  /**
   * Accepting makes Claude's proposal your draft: it posts and applies like any other. The next
   * finding that waits takes the focus; after the last, it says they are all answered.
   */
  accept(id: string): void;
  /** Accepts every finding that still waits, or only those of `ids`. */
  acceptAll(ids?: readonly string[]): void;
  /**
   * Goes to the last co-review: the next finding that waits, in the code. With none waiting, the
   * AI panel, which has what it read.
   */
  openCoReview(): void;
}

export const IJobService = createServiceId<IJobService>("jobService");

/** What the service asks of nit's server. */
export type JobApi = Pick<typeof Api, "job" | "asks" | "guide" | "learn" | "coreview" | "ask">;

export class JobService implements IJobService {
  constructor(
    private readonly _state: IStore<State>,
    private readonly _api: JobApi,
    private readonly _notifications: INotificationService,
    private readonly _review: Pick<IReviewService, "loadReview" | "getSelection" | "findAskAt">,
    private readonly _drafts: Pick<IDraftsService, "focusDraft" | "startComment" | "updateDraft" | "replaceDraft">,
    private readonly _navigation: Pick<INavigationService, "goToLine" | "openLocation">,
    private readonly _license: ILicenseService,
    private readonly _preferences: Pick<IPreferencesService, "updatePreferences">,
  ) {}

  // Handed to callbacks (a key, a sign-in's retry), so they are fields, bound.
  readonly startAsk = () => {
    const s = this._state.get();
    const file = currentFileOf(s);
    const selection = this._review.getSelection();
    if (!file || !selection || s.browse) return;
    const path = selection.side === "deletions" ? (file.prevName ?? file.name) : file.name;
    this._state.set({ asking: { path, side: selection.side, start: selection.start, end: selection.end }, peek: null });
  };
  readonly guide = async () => {
    try {
      const { job } = await this._api.guide();
      // The order arrives in the file list, and its foot says it is being made: the list is shown.
      this._started(job, this._showingFileList());
    } catch (error) {
      this._sayNotStarted(error, "Couldn't start the guide.");
    }
  };
  readonly learn = async () => {
    // Reading GitHub comes first and takes a while.
    this._notifications.notify("Reading the last 50 merged pull requests…");
    try {
      const { job } = await this._api.learn();
      this._started(job);
    } catch (error) {
      if (error instanceof Error && error.message.startsWith(GITHUB_SIGN_IN_ERROR))
        return this._notifications.notify("Sign in to GitHub to read past reviews.", {
          label: "Sign in",
          run: () => this._state.set({ settingsOpen: true, settingsSection: "github" }),
        });
      this._sayNotStarted(error, "Couldn't read past reviews.");
    }
  };
  readonly coreview = async (lens: Lens = "general", scope: "new" | "all" = "new") => {
    try {
      const { job } = await this._api.coreview(lens, scope);
      // Its progress is in the AI panel: shown in place of whatever panel the click came from.
      this._started(job, { ...NO_PANEL, agentOpen: true });
    } catch (error) {
      this._sayNotStarted(error, "Couldn't start the co-review.");
    }
  };

  catchUp() {
    // Through the job handler, so a job that ended while the connection was down still finishes here.
    void this._api.job().then(
      ({ job }) => job && this._onJob(job),
      () => {},
    );
  }

  handleEvent(event: AgentEvent) {
    if (event.type === "job") return this._onJob(event.job);
    if (event.type === "delta")
      this._state.set((s) =>
        s.job?.state === "running" ? { job: { ...s.job, answer: s.job.answer + event.text } } : {},
      );
  }

  reopen(thread: AskThread) {
    const index = this._state
      .get()
      .files.findIndex((f) => (thread.side === "deletions" ? (f.prevName ?? f.name) : f.name) === thread.path);
    if (index === -1) return this._notifications.error(`${thread.path} isn't in this review any more.`);
    this._state.set({ agentOpen: false });
    void this._navigation.goToLine(index, thread.side, thread.end);
    this._state.set({
      asking: { path: thread.path, side: thread.side, start: thread.start, end: thread.end, thread: thread.id },
      peek: null,
    });
  }

  async ask(question: string, lines = this._state.get().asking) {
    if (!lines || !question.trim()) return;
    // A question here is about these lines now, not a reopened conversation from before.
    const at = { path: lines.path, side: lines.side, start: lines.start, end: lines.end };
    if (this._state.get().asking?.thread) this._state.set({ asking: at });
    // A follow-up continues the lines' conversation, even one from earlier in the review.
    const s = this._state.get();
    const previous = s.job;
    const followUp =
      this._review.findAskAt(at)?.sessionId ??
      (previous?.kind === "ask" &&
      previous.at &&
      previous.at.path === at.path &&
      previous.at.start === at.start &&
      previous.at.end === at.end &&
      !s.asks.some((t) => t.outdated && t.sessionId === previous.sessionId)
        ? previous.sessionId
        : null);
    try {
      const { job } = await this._api.ask({ ...at, question, followUp });
      this._started(job);
    } catch (error) {
      this._sayNotStarted(error, "Couldn't ask AI.");
    }
  }

  commentFromAnswer(answer: string) {
    const { asking: at } = this._state.get();
    if (!at || !answer.trim()) return;
    this._state.set({
      anchor: at.start === at.end ? null : { side: at.side, line: at.start },
      cursor: { side: at.side, line: at.end },
      asking: null,
    });
    this._drafts.startComment();
    const id = this._state.get().editing;
    if (id) this._drafts.updateDraft(id, { body: answer.trim() });
  }

  accept(id: string) {
    const draft = this._state.get().drafts.find((d) => d.id === id);
    if (!draft || !isWaiting(draft)) return;
    const waiting = orderFindings(this._state.get());
    const next = waiting[(waiting.findIndex((d) => d.id === id) + 1) % waiting.length];
    this._drafts.replaceDraft({ ...draft, proposal: null });
    if (next && next.id !== id) this._drafts.focusDraft(next.id);
    else this._sayAnswered();
    this._notifications.info("Finding accepted", () => this._takeBack([draft]));
  }

  acceptAll(ids?: readonly string[]) {
    const all = orderFindings(this._state.get());
    const waiting = ids ? all.filter((d) => ids.includes(d.id)) : all;
    if (!waiting.length) return;
    for (const draft of waiting) this._drafts.replaceDraft({ ...draft, proposal: null });
    const said = waiting.length === 1 ? "Finding accepted" : `${waiting.length} findings accepted`;
    // Last, so it is the toast in front: the Undo.
    if (waiting.length === all.length) this._sayAnswered();
    this._notifications.info(said, () => this._takeBack(waiting));
  }

  /** Findings you accepted wait for your answer again, but for those you have changed or deleted since. */
  private _takeBack(findings: Draft[]) {
    for (const { id, body, suggestion, proposal } of findings) {
      const draft = this._state.get().drafts.find((d) => d.id === id);
      if (draft && draft.body === body && draft.suggestion === suggestion)
        this._drafts.replaceDraft({ ...draft, proposal });
    }
    if (findings.length === 1) this._drafts.focusDraft(findings[0].id);
  }

  openCoReview() {
    const s = this._state.get();
    const waiting = orderFindings(s);
    if (!waiting.length) return this._openPanel({ agentOpen: true });
    // From anywhere else it starts at the first; on the last it comes round again.
    const at = waiting.findIndex((d) => d.id === s.focused);
    this._drafts.focusDraft(waiting[(at + 1) % waiting.length].id);
  }

  /** Every finding has its answer: what you accepted is in your review, a click away. */
  private _sayAnswered() {
    const kept = this._state.get().drafts.filter((d) => !d.proposal).length;
    this._notifications.notify(
      "All findings answered",
      kept ? { label: `Review ${kept}`, run: () => this._openPanel({ reviewOpen: true, prOpen: false }) } : undefined,
    );
  }

  /** The conflict view takes the whole page, with no panels: a panel opens over the review instead. */
  private _openPanel(panel: Partial<State>) {
    this._state.set((s) => ({ ...(s.view === "conflicts" ? { view: "review" as const } : {}), ...panel }));
  }

  /** The file list shown, as its toggle does it: over the code in a narrow window, beside it else. */
  private _showingFileList(): Partial<State> {
    const s = this._state.get();
    if (isFilesPanelShown(s)) return {};
    return s.narrow ? { overlay: "files" } : { sidebar: true };
  }

  /** Claude needs signing in; `retry` reruns what failed once it is (ai/SignIn.tsx asks). */
  private _askToSignIn(retry: (() => void) | null) {
    this._state.set({ signIn: { retry } });
  }

  private _openReviewerSettings() {
    this._state.set({ settingsOpen: true, settingsSection: "reviewer" });
  }

  /** The job a request started, unless the live stream already brought it (and maybe its end). */
  private _started(job: Job, patch: Partial<State> = {}) {
    this._state.set((s) => (s.job?.id === job.id ? patch : { job, agentActivity: [], ...patch }));
  }

  private _onJob(job: Job) {
    const previous = this._state.get().job;
    const isNew = previous?.id !== job.id;
    this._state.set((s) => ({ job, agentActivity: isNew ? [] : s.agentActivity }));
    if (previous?.id === job.id && previous.state === "running" && job.state !== "running") void this._jobFinished(job);
  }

  private async _jobFinished(job: Job) {
    if (job.error === SIGN_IN_ERROR)
      return this._askToSignIn(
        job.kind === "review"
          ? () => void this.coreview()
          : job.kind === "guide"
            ? () => void this.guide()
            : job.kind === "learn"
              ? () => void this.learn()
              : // The same question about the same lines, wherever you are by then.
                () => {
                  if (!job.at) return;
                  this._state.set({ asking: job.at, peek: null });
                  void this.ask(job.question ?? "", job.at);
                },
      );
    // An open ask box shows its own error.
    if (job.state === "failed")
      return job.kind === "ask" && this._state.get().asking
        ? undefined
        : job.error === CODEX_SIGN_IN_ERROR || job.error === CODEX_KEY_ERROR
          ? this._notifications.notify(`${job.error} Run \`codex login\`, or add an OpenAI key.`, {
              label: "Settings",
              run: () => this._openReviewerSettings(),
            })
          : this._notifications.error(job.error ? `AI couldn't finish: ${job.error}` : "AI couldn't finish.");
    // A finished answer is saved with its lines' conversation: fetch those to show it there.
    if (job.kind === "ask" && job.state === "done")
      return void this._api.asks().then(
        (asks) => this._state.set({ asks }),
        () => {},
      );
    if (job.kind === "guide" && job.state === "done") {
      this._preferences.updatePreferences({ guided: true });
      await this._review.loadReview(); // the guide comes with the review
      // Shown where the list is; a list closed meanwhile would show nothing.
      if (!isFilesPanelShown(this._state.get()))
        this._notifications.notify("Reading order ready", {
          label: "Show",
          run: () => this._state.set(this._showingFileList()),
        });
      return;
    }
    if (job.kind === "learn" && job.state === "done") {
      if (!job.found) return this._notifications.notify("No problem came up in more than one pull request");
      await this._review.loadReview(); // REVIEW.md is in the diff now
      return this._notifications.notify(`Added ${job.found} ${job.found === 1 ? "rule" : "rules"} to REVIEW.md`, {
        label: "Show",
        // In the diff when it changed there; else the file as it is, which has the rules all the same.
        run: () => this._navigation.openLocation({ path: "REVIEW.md", line: 1 }),
      });
    }
    if (job.state === "stopped" || job.kind !== "review") return;
    await this._review.loadReview(); // the proposals are drafts now
    const report = job.report;
    const read = report ? ` · read ${report.covered.length} of ${report.files} files` : "";
    // An empty review is a result: what it covered is a click away.
    if (!job.found)
      return this._notifications.notify(`AI found nothing to raise${read}`, {
        label: "What it checked",
        run: () => this._openPanel({ agentOpen: true }),
      });
    this._notifications.notify(`AI proposed ${job.found} ${job.found === 1 ? "comment" : "comments"}${read}`, {
      label: "Review",
      run: () => {
        const first = orderFindings(this._state.get())[0];
        // Answered meanwhile, from the code or the review sheet.
        if (first) this._drafts.focusDraft(first.id);
        else this._sayAnswered();
      },
    });
  }

  private _sayNotStarted(error: unknown, fallback: string) {
    sayAiNotStarted(error, fallback, this._notifications, this._license);
  }
}
