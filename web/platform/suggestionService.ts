import type { FileDiffEditCompleteEvent, FileDiffMetadata } from "@pierre/diffs";
import { Editor, type EditorFactory } from "@pierre/diffs/edit";
import type { IDraftsService } from "./draftsService";
import { createServiceId } from "./instantiation";
import type { INotificationService } from "./notificationService";
import { currentFileOf, type IReviewService } from "./reviewService";
import type { State } from "./state";
import type { IStore } from "./store";

/** The store's field this service owns (`suggesting`), and what it reads and opens. */
export type SuggestionSlice = Pick<
  State,
  "suggesting" | "drafts" | "files" | "current" | "editing" | "focused" | "browse" | "searchOpen"
>;

/**
 * Suggestions are typed into the diff itself with Pierre's editor: the commented lines on the
 * new side become editable in place, highlighted, with undo. Ending the session always
 * rejects the edit, so the review's diff never changes; the edited lines become the draft's
 * suggestion and the comment reopens.
 */
export interface ISuggestionService {
  /** ⌘⇧S on a draft (or "Suggest a change"): edit its lines in the diff. */
  startSuggestion(draftId: string): Promise<void>;
  /** ⌘↵ keeps the edit as the suggestion; Esc drops it. Ending the edit runs `completeSuggestion`. */
  finishSuggestion(isKept: boolean): void;
  /**
   * The edit session ended. The suggestion is the edited text between the unchanged lines
   * before and after the commented range, compared exactly; an edit outside it is refused
   * rather than guessed at.
   */
  completeSuggestion(event: FileDiffEditCompleteEvent<unknown, undefined>): Promise<void>;
  /** Pierre's EditProvider factory: every editor attaches through this service. */
  // biome-ignore lint/suspicious/noExplicitAny: one factory serves any annotation type
  readonly createEditor: EditorFactory<any, undefined>;
}

export const ISuggestionService = createServiceId<ISuggestionService>("suggestionService");

const lineText = (file: FileDiffMetadata, n: number) => (file.additionLines[n - 1] ?? "").replace(/\r?\n$/, "");

export class SuggestionService implements ISuggestionService {
  /** What ending the edit session means: Esc drops it. ⌘↵ keeps it, and so does going elsewhere. */
  private _decision: "save" | "cancel" = "save";

  constructor(
    private readonly _state: IStore<SuggestionSlice>,
    private readonly _review: Pick<IReviewService, "openFile" | "hydrateFile" | "getFileContents">,
    private readonly _drafts: Pick<IDraftsService, "updateDraft" | "letGo">,
    private readonly _notifications: INotificationService,
  ) {}

  async startSuggestion(draftId: string) {
    const s = this._state.get();
    const draft = s.drafts.find((d) => d.id === draftId);
    if (!draft || draft.side !== "additions" || draft.start === 0 || draft.replyTo) return;
    const index = s.files.findIndex((f) => f.name === draft.path);
    if (index === -1) return;
    const opening = this._review.openFile(index);
    if (opening) await opening;
    await this._review.hydrateFile(index, true); // the editor needs the whole new file
    if (this._state.get().files[index]?.isPartial)
      return this._notifications.error("Couldn't load the file to edit it.");
    this._decision = "save";
    this._state.set({
      editing: null,
      focused: null,
      suggesting: { draftId, path: draft.path, start: draft.start, end: draft.end, ending: false },
    });
  }

  finishSuggestion(isKept: boolean) {
    this._decision = isKept ? "save" : "cancel";
    this._state.set((s) => (s.suggesting ? { suggesting: { ...s.suggesting, ending: true } } : {}));
  }

  async completeSuggestion(event: FileDiffEditCompleteEvent<unknown, undefined>) {
    const suggesting = this._state.get().suggesting;
    this._state.set({ suggesting: null });
    if (!suggesting) return;
    // Gone to another file meanwhile, the comment stays where it is: opened there, unseen, it
    // would hold the keyboard.
    const reopen = () => {
      const s = this._state.get();
      if (s.files[s.current]?.name === suggesting.path && !s.browse && !s.searchOpen)
        this._state.set({ editing: suggesting.draftId, focused: suggesting.draftId });
      else this._drafts.letGo(suggesting.draftId);
    };
    if (this._decision === "cancel") return reopen();
    const file = this._state.get().files.find((f) => f.name === suggesting.path);
    const before = file ? (await this._review.getFileContents(file)).new : null;
    const after = event.newFile?.contents ?? null;
    if (before === null || after === null) return reopen();
    const was = before.split("\n");
    const now = after.split("\n");
    const head = suggesting.start - 1;
    const tail = was.length - suggesting.end;
    const sameOutside =
      now.length >= head + tail &&
      was.slice(0, head).every((l, i) => l === now[i]) &&
      was.slice(was.length - tail).every((l, i) => l === now[now.length - tail + i]);
    if (!sameOutside) {
      const range =
        suggesting.start === suggesting.end
          ? `line ${suggesting.start}`
          : `lines ${suggesting.start}–${suggesting.end}`;
      this._notifications.info(`Edits outside ${range} can't be a suggestion. Kept the last one.`);
      return reopen();
    }
    const suggestion = now.slice(head, now.length - tail).join("\n");
    const original = was.slice(head, was.length - tail);
    this._state.set((s) => ({
      drafts: s.drafts.map((x) => (x.id === suggesting.draftId ? { ...x, anchor: original } : x)),
    }));
    this._drafts.updateDraft(suggesting.draftId, {
      suggestion: suggestion === original.join("\n") ? null : suggestion,
    });
    reopen();
  }

  // biome-ignore lint/suspicious/noExplicitAny: one factory serves any annotation type
  readonly createEditor: EditorFactory<any, undefined> = (type, options, key) =>
    new Editor(
      type,
      {
        ...options,
        onAttach: (editor, component) => {
          options?.onAttach?.(editor, component);
          if (editor.type === "file-diff") this._attach(editor as Editor<"file-diff", unknown, undefined>);
        },
      },
      key,
    );

  /** The editor is ready: put the draft's earlier suggestion back, select the lines, focus. */
  private _attach(editor: Editor<"file-diff", unknown, undefined>) {
    const suggesting = this._state.get().suggesting;
    const file = currentFileOf(this._state.get());
    const d = this._state.get().drafts.find((x) => x.id === suggesting?.draftId);
    if (!suggesting || !file || !d) return;
    let last = suggesting.end;
    if (d.suggestion !== null) {
      editor.applyEdits(
        [
          {
            range: {
              start: { line: suggesting.start - 1, character: 0 },
              end: { line: suggesting.end - 1, character: lineText(file, suggesting.end).length },
            },
            newText: d.suggestion,
          },
        ],
        false,
      );
      last = suggesting.start + d.suggestion.split("\n").length - 1;
    }
    editor.focus({ lineNumber: suggesting.start, preventScroll: true });
    const lastText = d.suggestion !== null ? (d.suggestion.split("\n").at(-1) ?? "") : lineText(file, suggesting.end);
    editor.setSelections([
      {
        start: { line: suggesting.start - 1, character: 0 },
        end: { line: last - 1, character: lastText.length },
        direction: "forward",
      },
    ]);
  }
}
