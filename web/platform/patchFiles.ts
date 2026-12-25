import { type FileDiffMetadata, INDEX_LINE_METADATA, processFile } from "@pierre/diffs";
import type { PatchFile } from "./types";

/** What parsing a file's hunks fills in; everything else comes from its header. */
const LINES = [
  "hunks",
  "splitLineCount",
  "unifiedLineCount",
  "additionLines",
  "deletionLines",
  "additionCharacterCount",
  "deletionCharacterCount",
] as const;

/** Each file's added and removed line counts, known before its hunks are parsed. */
const counts = new WeakMap<FileDiffMetadata, { add: number; del: number }>();

/** A file's added and removed line counts, if they were counted without parsing it. */
export const countsOf = (file: FileDiffMetadata) => counts.get(file);

/**
 * Walks the patch once for `part`: each call says how often it was found since the last call,
 * before `to`. One walk for all files: searching from each file afresh rescans to the next hit,
 * which for a review of only new files (no line starts with "-") is the rest of the patch.
 */
function counter(patch: string, part: string) {
  let at = patch.indexOf(part);
  return (to: number) => {
    let n = 0;
    for (; at !== -1 && at < to; at = patch.indexOf(part, at + 1)) n++;
    return n;
  };
}

/**
 * A git patch cut into its files' parts as the server cuts it (`parts_of` in `review.rs`): from
 * one `diff --git` line to the next, each file's header up to its first hunk, the hunks' lines
 * that start with + and −, and the whole part.
 */
export function patchParts(patch: string): (PatchFile & { text: string })[] {
  const starts = patch.startsWith("diff --git") ? [0] : [];
  for (let at = patch.indexOf("\ndiff --git"); at !== -1; at = patch.indexOf("\ndiff --git", at + 1))
    starts.push(at + 1);
  const [added, removed] = [counter(patch, "\n+"), counter(patch, "\n-")];
  let firstHunk = patch.indexOf("\n@@ ");
  return starts.map((start, i) => {
    const end = starts[i + 1] ?? patch.length;
    if (firstHunk !== -1 && firstHunk < start) firstHunk = patch.indexOf("\n@@ ", start);
    const body = firstHunk === -1 || firstHunk >= end ? end : firstHunk + 1;
    // The header's ---/+++ lines aren't counted; the hunks' lines start after the newline at body - 1.
    added(body - 1);
    removed(body - 1);
    return {
      head: patch.slice(start, body),
      add: added(end - 1),
      del: removed(end - 1),
      text: patch.slice(start, end),
    };
  });
}

/**
 * A review's files, as Pierre's `parsePatchFiles` reads them, from the server's list of their parts:
 * each file's header is read up front and its hunks the first time something reads them (the whole
 * patch of a 100,000-file review took 1.5 s to parse). A small patch comes with the list. A big
 * one's parts come apart (`add`, `addWhole`): the file shown first, then the whole patch. A file
 * read before its part came reads as its header alone, and is made again once it is in (`arrived`),
 * so what drew it draws it again.
 */
export class PatchParts {
  /** The files, in the patch's order. */
  readonly files: FileDiffMetadata[] = [];
  private readonly texts: (string | undefined)[];
  /** Each file's place in the server's list. */
  private readonly places = new WeakMap<FileDiffMetadata, number>();
  private readonly missed = new Set<FileDiffMetadata>();

  constructor(
    private readonly list: readonly PatchFile[],
    /** The patch's fingerprint: what its parts are asked for by, and its files' cache keys. */
    readonly rev: string,
    patch: string | null,
  ) {
    this.texts = new Array(list.length);
    for (let i = 0; i < list.length; i++) {
      const file = this._file(i);
      if (file) this.files.push(file);
    }
    if (patch !== null) this.addWhole(patch);
  }

  /** Whether every file's part is here. */
  get complete() {
    return this.list.every((f, i) => this.texts[i] !== undefined || f.add + f.del === 0);
  }

  /** The places in the list of these files whose lines aren't here yet. */
  lacking(files: readonly (FileDiffMetadata | undefined)[]): number[] {
    const places = files.map((f) => (f ? this.places.get(f) : undefined));
    return places.filter(
      (i): i is number => i !== undefined && this.texts[i] === undefined && this.list[i].add + this.list[i].del > 0,
    );
  }

  /** The part of the file at place `i` in the list. */
  add(i: number, text: string) {
    this.texts[i] ??= text;
  }

  /** The whole patch: false, and nothing taken, when it isn't the one the list was made from. */
  addWhole(patch: string) {
    const parts = patchParts(patch);
    if (parts.length !== this.list.length || parts.some((p, i) => p.head !== this.list[i].head)) return false;
    for (const [i, p] of parts.entries()) this.add(i, p.text);
    return true;
  }

  /** Files read before their lines came that have them now, each with a new copy to draw. */
  arrived() {
    const now = new Map<FileDiffMetadata, FileDiffMetadata>();
    for (const file of this.missed) {
      const i = this.places.get(file) as number;
      if (this.texts[i] === undefined) continue;
      this.missed.delete(file);
      const again = this._file(i);
      if (again) now.set(file, again);
    }
    return now;
  }

  private _file(i: number) {
    const { head, add, del } = this.list[i];
    const cacheKey = `p${this.rev}-${i}`;
    const file = plainHeader(head, cacheKey) ?? processFile(head, { cacheKey, isGitDiff: true });
    if (!file) return undefined;
    // A new or deleted file's patch already holds every line of it. Pierre won't hydrate those (and
    // needn't); left partial, suggestions and the whole-file view refused them.
    if (file.type === "new" || file.type === "deleted") file.isPartial = false;
    counts.set(file, { add, del });
    this.places.set(file, i);
    if (add + del > 0) this._defer(file, i);
    return file;
  }

  /** Puts off parsing a file's hunks until one of the fields they fill is read or written. */
  private _defer(file: FileDiffMetadata, i: number) {
    const header = { ...file }; // what it reads as until its part is in, or if that doesn't parse
    const load = (text: string) => {
      const full = processFile(text, { cacheKey: file.cacheKey, isGitDiff: true }) ?? header;
      for (const key of LINES)
        Object.defineProperty(file, key, { value: full[key], writable: true, enumerable: true, configurable: true });
    };
    for (const key of LINES)
      Object.defineProperty(file, key, {
        get: () => {
          const text = this.texts[i];
          if (text === undefined) {
            this.missed.add(file);
            return header[key];
          }
          load(text);
          return file[key];
        },
        set: (value) => {
          const text = this.texts[i];
          if (text !== undefined) load(text);
          Object.defineProperty(file, key, { value, writable: true, enumerable: true, configurable: true });
        },
        enumerable: true,
        configurable: true,
      });
  }
}

/**
 * A plain header (a file changed, added or removed, its names unquoted and its mode unchanged) read
 * as Pierre's `processFile` reads it, without copying each field out of the patch: Pierre's copies
 * (a TextEncoder round trip each) were most of reading 100,000 headers. Null for any other header,
 * which Pierre reads.
 */
export function plainHeader(header: string, cacheKey: string): FileDiffMetadata | null {
  if (header.includes('"') || header.includes("\t") || header.includes("\r")) return null;
  const lines = header.split("\n");
  const added = lines[1].startsWith("new file mode ");
  const removed = lines[1].startsWith("deleted file mode ");
  const at = added || removed ? 2 : 1;
  if (lines.length !== at + 4 || lines[at + 3] !== "") return null;
  const index = lines[at].match(INDEX_LINE_METADATA);
  const [old, now] = [lines[at + 1], lines[at + 2]];
  if (!index || !old.startsWith("--- ") || !now.startsWith("+++ ")) return null;
  const nameOf = (line: string) => {
    const name = line.slice(4).trim();
    return name.startsWith("a/") || name.startsWith("b/") ? name.slice(2) : name;
  };
  const [oldName, newName] = [nameOf(old), nameOf(now)];
  return {
    name: newName === "/dev/null" ? oldName : newName,
    prevName: undefined,
    type: added ? "new" : removed ? "deleted" : "change",
    hunks: [],
    splitLineCount: 0,
    unifiedLineCount: 0,
    isPartial: true,
    additionLines: [],
    deletionLines: [],
    additionCharacterCount: 0,
    deletionCharacterCount: 0,
    cacheKey,
    prevObjectId: index[1],
    newObjectId: index[2],
    ...(index[3] || at === 2 ? { mode: index[3] ?? lines[1].slice(added ? 13 : 17).trim() } : {}),
  };
}
