export type Side = "additions" | "deletions";

/** Why Claude proposed a comment: what it checked, and the rule it relies on. */
export type Proposal = {
  /** CONFIRMED: Claude read the evidence. PLAUSIBLE: one unverified assumption (asked as a question). */
  verdict: "CONFIRMED" | "PLAUSIBLE";
  severity: "important" | "nit";
  /** The input or state that makes it fail. */
  trigger: string | null;
  /** file:line locations Claude read to support it. */
  evidence: string[];
  /** The project guideline it cites, quoted from the base branch. */
  guideline: { file: string; quote: string } | null;
  /** `structure`: about how the change is built, not a bug. */
  kind?: "structure";
  /** You dismissed it. It stays where it was, folded, to come back to: never posted. */
  dismissed?: boolean;
};

export type Draft = {
  id: string;
  path: string;
  side: Side;
  start: number;
  end: number;
  body: string;
  /** Replacement text for lines start..end on the additions side, or null. */
  suggestion: string | null;
  /** The commented lines' text when the draft was written, used to re-anchor it later. */
  anchor: string[];
  /** A reply to an existing GitHub review thread (its id), posted with the review. */
  replyTo?: string | null;
  /** Set while this is Claude's proposal: never posted or applied until the reviewer accepts it. */
  proposal?: Proposal | null;
  /** The thread with your coding agent under it, oldest first. nit writes it, never the page. */
  replies?: Reply[];
  createdAt: number;
  updatedAt: number;
};

/** One message under a comment, between you and your coding agent (`nit mcp`'s `reply`). */
export type Reply = {
  from: "agent" | "you";
  body: string;
  at: number;
  /** The agent's: the files it changed since its last answer (git's status letter and path). */
  files?: { status: string; path: string }[];
  /** Set when what it changed was kept, for /api/drafts/{id}/changes. */
  after?: string;
};

/** Your coding agent's place in the review: listening, and the comments it took and hasn't answered. */
export type Desk = { listening: boolean; working: string[] };

/** A file's part of a review's patch, as the file list has it: its header, and its +/− lines. */
export type PatchFile = { head: string; add: number; del: number };

/** Where the repository is on its host, read from git alone (`host_web` in nit-repo's git.rs). */
export type HostWeb = {
  /** The repository's page: `https://host/owner/name`. */
  url: string;
  /** How the host writes its addresses; an unknown host is taken to write them as GitHub does. */
  kind: "github" | "gitlab" | "bitbucket" | "gitea";
  host: string;
  /** A commit of this branch the host has; null when the branch was never pushed. */
  commit: string | null;
  branch: string | null;
  /** The pull request the review was opened for. */
  pr: number | null;
};

export type ReviewData = {
  /** Where the repository is on its host; null without an origin nit can read. */
  web: HostWeb | null;
  repo: string;
  branch: string;
  base: string;
  /** The base is the origin's default branch: the host wasn't asked which one the pull request is against. */
  baseAssumed: boolean;
  mergeBase: string;
  /** Each file's part of the patch, in the patch's order. */
  files: PatchFile[];
  /** The whole patch when it is small; a bigger one is fetched apart by its fingerprint (`rev`). */
  patch: string | null;
  /** The patch's fingerprint: the same patch has the same one. */
  rev: string;
  /** The page has this patch (it asked with `have`): `files` and `patch` are left out. */
  same: boolean;
  /** How many changes to the working tree it includes; null when another branch is checked out. */
  seen: number | null;
  drafts: Draft[];
  /** Changed files that aren't the change itself: generated, tests, docs (others are code). */
  categories: Record<string, FileCategory>;
  /** Files marked viewed whose diff hasn't changed since. */
  viewed: string[];
  /** Files marked viewed whose diff has changed since: to look at again. */
  changedSinceViewed: string[];
  asks: AskThread[];
  /** Claude's reading order for the files, if you asked for one. */
  guide: GuideChapter[] | null;
  /** What the last co-review of this review covered, when there was one. */
  coreview: CoReview | null;
};

/** What a co-review looks hardest at; `general` is everything (`LENSES` in nit-ai's coreview.rs). */
export type Lens = "general" | "structure" | "security" | "data" | "api" | "performance" | "risks";
export const LENSES: { id: Lens; label: string }[] = [
  { id: "general", label: "General" },
  { id: "structure", label: "Structure" },
  { id: "security", label: "Security" },
  { id: "data", label: "Data and migrations" },
  { id: "api", label: "API compatibility" },
  { id: "performance", label: "Performance" },
  { id: "risks", label: "Hidden risks" },
];

/**
 * What a co-review did, whether or not it proposed anything: the changed files it read, what it
 * followed beyond the diff, what it looked into and let go, and what it couldn't check. nit
 * checked every path in it against the diff.
 */
export type CoReview = {
  at: number;
  /** Files in the change when it was reviewed. */
  files: number;
  found: number;
  dropped: { reason: string; body: string }[];
  summary: string | null;
  covered: { path: string; note: string }[];
  traced: { what: string; evidence: string[] }[];
  cleared: { path: string; line: number | null; concern: string; why: string; evidence: string[] }[];
  /** What the reviewer still couldn't verify after nit sent it back to check. */
  unchecked: { path: string | null; what: string }[];
  /** Changed behaviour no test in the change touches, by nit's own reading; none in a report from before 1.15.1. */
  untested?: { path: string | null; what: string }[];
  /** Changed code it didn't say it read; generated files and docs don't count. */
  unread: string[];
  guidelines: { inline: string[]; indexed: number };
  lens: Lens;
  /** The commit it reviewed. */
  head: string;
  /** It reviewed only what changed since this commit, the last co-review's. */
  since: string | null;
  /** Earlier proposals the commits since resolved, taken off the diff. */
  resolved: { path: string; line: number; body: string }[];
  /** How the change is built: a line always, and what it noticed short of a comment. */
  structure: { said: string; notes: { path: string | null; line: number | null; note: string }[] };
};

/** A few files that belong together, in the order to read them. */
export type GuideChapter = { title: string; why: string; files: string[] };

export type FileCategory = "generated" | "test" | "docs" | "formatting";

/** A conversation with Claude about some lines, kept for the review so you can come back to it. */
export type AskThread = {
  id: string;
  path: string;
  side: Side;
  start: number;
  end: number;
  turns: { question: string; answer: string; at: number }[];
  /** Claude's session, so a follow-up continues the same conversation. */
  sessionId: string | null;
  updatedAt: number;
  /** The lines' text when asked, to follow them when the file changes. */
  anchor: string[];
  /** The lines are gone from the file: kept to read, but no longer placed or continued. */
  outdated?: boolean;
};

export type FileContents = { old: string | null; new: string | null };

/** A definition found by a grammar's tags query. Lines are 1-based. */
export type Symbol = {
  name: string;
  /** function, method, class, interface, module, type, constant… (from the query's capture name) */
  kind: string;
  line: number;
  startCol?: number;
  endLine: number;
  endCol?: number;
  nameLine: number;
  nameCol: number;
  /**
   * In the outline: whether the file exports it, where the language's syntax says (JavaScript,
   * TypeScript, Go, Rust, Java, C#). Unset elsewhere, and for tests and nested JS/TS symbols.
   */
  exported?: boolean;
};

/** A place in the repo, for definitions and references. */
export type Location = {
  path: string;
  line: number;
  col: number;
  /** The line's text, trimmed. */
  text: string;
  /** The definition's code (up to ~15 lines), when this is a definition. */
  snippet?: string;
  snippetStart?: number;
  kind?: string;
  /** The file is part of this review's diff. */
  inDiff: boolean;
  /** The line itself was added or changed in this diff. */
  changed: boolean;
  /** Who found it: a language server, or nit's own reading. */
  source?: "lsp" | "tree-sitter";
  /**
   * A place outside the review (a dependency, the standard library): read-only, known to the
   * server by `id` (`/api/outside`), with its package and the server's hover at it.
   */
  outside?: { id: number; package: string | null; version: string | null; hover: string | null };
  /**
   * A declaration this change removed, as the base had it: on the old side of its file (`side`
   * is `deletions`, and `line` the base's line).
   */
  removed?: boolean;
  side?: Side;
};

/** More of an outside place's file (`/api/outside`); `source` is null for a big or binary file. */
export type OutsideSource = {
  path: string;
  line: number;
  package: string | null;
  version: string | null;
  start: number;
  source: string | null;
};

export type ThreadComment = {
  id: string;
  author: string;
  avatar: string | null;
  body: string;
  createdAt: string;
  url: string;
};

/** A review thread already on the pull request. `line` is null for file-level or outdated threads. */
export type Thread = {
  id: string;
  path: string;
  side: Side;
  line: number | null;
  startLine: number | null;
  subject: "line" | "file";
  resolved: boolean;
  outdated: boolean;
  comments: ThreadComment[];
};

export type PullRequest = {
  number: number;
  title: string;
  url: string;
  state: string;
  headSha: string;
  /** The branch it is against, as this checkout has it (`origin/main`). */
  base?: string | null;
  /** Where its own diff starts in this checkout; null when its base was never fetched. */
  mergeBase?: string | null;
};

/** What a review can be compared with (`/api/bases`). */
export type Bases = {
  base: string;
  /** Its own base, for a pull request opened by number. */
  pullRequest: string | null;
  default: string | null;
  /** What this folder was compared with before, the latest first. */
  used: string[];
  /** Its branches and its remotes', the latest first. */
  branches: string[];
};

/** A CI check on the PR's head commit, as GitHub's checks box shows it. */
export type Check = {
  name: string;
  state: "success" | "failure" | "pending" | "neutral";
  url: string | null;
  /** The status's description, or how the run ended. */
  summary: string | null;
};

/** A line a check flagged (a lint error, a failing test's line), on the PR's head commit. */
export type CheckAnnotation = {
  id: string;
  check: string;
  path: string;
  start: number;
  end: number;
  level: "failure" | "warning" | "notice";
  title: string | null;
  message: string;
};

export type GitHubState =
  /** `signedOut`: the reason is a missing sign-in, the one case a sign-in puts right. */
  | { status: "unavailable"; reason: string; signedOut?: boolean }
  | {
      status: "ready";
      pr: PullRequest;
      viewer: string;
      threads: Thread[];
      /** The PR's description, as written (Markdown). */
      body: string;
      author: { login: string; avatar: string } | null;
      draft: boolean;
      openedAt: number;
      checks: Check[];
      annotations: CheckAnnotation[];
      /** What reviews say so far, where the branch's rules ask for them; null where they don't. */
      decision?: "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | null;
      /** Your latest review that counts (not one still pending), if you gave one. */
      myReview?: MyReview | null;
      /** Whether local lines match the PR: same commit and nothing uncommitted. */
      local: { headSha: string; dirty: boolean };
    };

/** How the code under review moved since the page loaded it (nit's watcher, or GitHub). */
export type CodeChange = {
  commits: number;
  forcePushed: boolean;
  baseMoved: boolean;
  files: boolean;
  /** When all of it came while your coding agent was on your comments: the files it changed. */
  agent?: string[];
  /** How many changes to the working tree nit had seen; null for a change on GitHub, which only a refresh brings here. */
  seen: number | null;
};

export type MyReview = {
  state: "APPROVED" | "CHANGES_REQUESTED" | "COMMENTED" | "DISMISSED";
  /** Milliseconds since 1970. */
  at: number | null;
  url: string;
};

export type ReviewEvent = "COMMENT" | "APPROVE" | "REQUEST_CHANGES";

export type PostResult = {
  url: string | null;
  posted: string[];
  /** Drafts posted as file comments because their lines aren't in the PR's diff. */
  asFileComments: string[];
  failed: { id: string; error: string }[];
  /** GitHub took the comments and refused the verdict: they wait in your pending review there. */
  submitError?: string | null;
};

/** One line matching a repo-wide search. Columns and ranges count UTF-16 units. */
export type SearchMatch = {
  path: string;
  line: number;
  text: string;
  ranges: [number, number][];
  /** Up to two lines either side, for the excerpt the match is shown in. */
  before: string[];
  after: string[];
};
/** A line of the base the change removed: its path and line there. */
export type RemovedMatch = { path: string; line: number; text: string };
export type SearchResult = {
  matches: SearchMatch[];
  /** More files are left to search; pass `next` back for the next page. */
  truncated: boolean;
  next: string | null;
  /** Set when a regex didn't compile and the literal text was searched for instead. */
  regexError?: string;
};

/** What the agent did with one draft comment. */
export type AgentOutcome = { id: string; status: "done" | "skipped" | "question"; note: string };

/** One agent pass over the drafts, kept per review so results and undo outlive a restart. */
export type AgentRun = {
  id: string;
  drafts: string[];
  startedAt: number;
  endedAt: number | null;
  state: "running" | "done" | "stopped" | "failed" | "undone";
  /** Snapshot trees before and after (snapshot.ts). */
  before: string;
  after: string | null;
  files: { status: string; path: string }[];
  outcomes: AgentOutcome[];
  error: string | null;
  costUsd: number | null;
  /** The Agent SDK session, resumed by the next pass. */
  sessionId: string | null;
};

/** Your preferences, shared by every review (nit's settings screen; kept in nit's database). */
export type Prefs = {
  /** Code size in the diff and files, px. */
  fontSize: number;
  /** Long lines wrap instead of scrolling sideways. */
  wrap: boolean;
  /** How changed lines are marked in the gutter. */
  indicators: "bars" | "classic" | "none";
  /** How a changed line shows what changed in it: by syntax token (words where nit can't read the language), by word, by character. */
  inlineChanges: "syntax" | "word" | "char" | "none";
  /** Claude's model for co-review, questions and apply; "default" is Claude Code's own choice. */
  /** Claude Code's model, by the name Claude Code lists it under; `default` is its own choice. */
  model: string;
  effort: "default" | "low" | "medium" | "high" | "xhigh" | "max";
  /** Co-review may propose nitpicks (at most two). */
  nits: boolean;
  /** How Claude signs in: Claude Code's own login, or the API key saved in nit (your keychain). */
  auth: "login" | "apiKey";
  /** Files set aside in the file list (and skipped by j/k); search and links still open them. */
  hideGenerated: boolean;
  hideTests: boolean;
  hideDocs: boolean;
  hideViewed: boolean;
  /** Diff ignoring whitespace (git diff -w); files where only whitespace changed are set aside. */
  hideWhitespace: boolean;
  /** Changes that only move line breaks: a call reflowed over more lines. */
  hideLayout: boolean;
  /** Those, where a trailing comma was also added or dropped. */
  hideTrailingCommas: boolean;
  /** One-line imports put in another order. */
  hideImportOrder: boolean;
  /** List files in Claude's reading order (when there is one) instead of as a tree. */
  guided: boolean;
  /**
   * What runs AI (questions, the reading order, co-review, applying comments): an API key (`nit`),
   * Claude Code, Codex, or any agent that speaks ACP. `auto`: an API key when a key or a
   * model server is saved for it, else Claude Code.
   */
  reviewer: "auto" | "nit" | "claude" | "codex" | "acp";
  /** Whose API nit's own engine calls; `auto` is the first saved: Anthropic, OpenAI, a model server. */
  nitProvider: "auto" | "anthropic" | "openai" | "compatible";
  /** The model, as the provider names it; empty is Claude Opus on Anthropic. */
  nitModel: string;
  /** A server that speaks OpenAI's chat API, up to its version: `http://localhost:11434/v1`. */
  nitUrl: string;
  nitEffort: "default" | "low" | "medium" | "high" | "xhigh" | "max";
  /** The ACP agent nit knows by name (`opencode`, `antigravity-acp`); empty to start `acpCommand`. */
  acpAgent: string;
  /** The command that starts an ACP agent nit doesn't know by name: `my-agent --acp`. */
  acpCommand: string;
  /** The ACP agent's model, by the value the agent lists; empty is the agent's own. */
  acpModel: string;
  /** How hard the ACP agent thinks, by the value the agent lists; empty is the agent's own. */
  acpEffort: string;
  /** How Codex signs in: its own login (`codex login`), or the OpenAI key saved in nit. */
  codexAuth: "login" | "apiKey";
  /** A Codex model name; empty is Codex's own default. */
  codexModel: string;
  codexEffort: "default" | "low" | "medium" | "high" | "xhigh";
  /** How often an open pull request is checked for changes, in seconds; 0 is off. */
  pollSeconds: number;
  /** Files marked viewed are kept the same here and on the pull request. */
  syncViewed: boolean;
};

export const DEFAULT_PREFS: Prefs = {
  fontSize: 12.5,
  wrap: false,
  indicators: "bars",
  inlineChanges: "syntax",
  model: "default",
  effort: "default",
  nits: true,
  auth: "login",
  hideGenerated: true,
  hideTests: false,
  hideDocs: false,
  hideViewed: false,
  hideWhitespace: false,
  hideLayout: false,
  hideTrailingCommas: false,
  hideImportOrder: false,
  guided: true,
  reviewer: "auto",
  nitProvider: "auto",
  nitModel: "",
  nitUrl: "",
  nitEffort: "default",
  codexAuth: "login",
  codexModel: "",
  codexEffort: "default",
  acpAgent: "",
  acpCommand: "",
  acpModel: "",
  acpEffort: "",
  pollSeconds: 30,
  syncViewed: true,
};

/** Your GitHub login for this repo's host: the token saved in nit, else the GitHub CLI's. */
export type GitHubAccount = { host: string; source: "nit" | "gh" | null; login: string | null; saved: boolean };

/** A command as configured: the value in your config file, and the one in effect here and where it's from. */
export type CommandSetting = { yours: string | null; effective: { run: string; from: string } | null };
export type CommandSettings = { file: string; editable: boolean; checkout: CommandSetting; editor: CommandSetting };

/** Claude Code's sign-in, as the page sees it. */
/** An agent that speaks ACP and is on this machine's PATH, as `/api/agents` lists it. */
export type KnownAgent = {
  /** Its id in the ACP registry, and in config.toml (`ai.acp.agent`). */
  id: string;
  name: string;
  /** What nit starts it with: `opencode acp`. */
  command: string;
};

/** Something an ACP agent lets a session choose between: its model, how hard it thinks. */
export type AgentChoice = {
  id: string;
  name: string;
  /** What kind of choice it is, when the agent says: `model`, `thought_level`. */
  category: string | null;
  /** The value the agent uses until another is chosen. */
  current: string;
  values: { value: string; name: string }[];
};

/** `/api/agents/choices`: what the chosen agent offers, or why it couldn't be asked. */
export type AgentChoices = { choices?: AgentChoice[]; error?: string };

export type AuthStatus = {
  installed: boolean;
  loggedIn: boolean;
  method: string | null;
  /** An API key is saved in nit (your keychain). The key itself never leaves the server. */
  hasKey: boolean;
};

/** A run or job that failed because Claude needs signing in again carries exactly this error. */
export const SIGN_IN_ERROR = "Claude isn't signed in, or its sign-in expired.";
export const CODEX_SIGN_IN_ERROR = "Codex isn't signed in, or its sign-in expired.";
export const CODEX_KEY_ERROR = "The OpenAI API key saved in nit was refused. Replace it in Settings → AI.";

/** A request that needs GitHub, made with no sign-in, fails with an error that starts so. */
export const GITHUB_SIGN_IN_ERROR = "Not signed in to GitHub.";

/**
 * What a read-only job is for: a co-review, a question about some lines, the reading guide, or
 * rules for REVIEW.md from past reviews.
 */
export type JobKind = "review" | "ask" | "guide" | "learn";

export type Job = {
  id: string;
  kind: JobKind;
  state: "running" | "done" | "stopped" | "failed";
  startedAt: number;
  endedAt: number | null;
  error: string | null;
  /** review: proposals kept, and findings dropped by nit's checks (with why). */
  found: number;
  dropped: { reason: string; body: string }[];
  summary: string | null;
  /** ask: where, the question, and the answer as it streams. */
  at: { path: string; side: Side; start: number; end: number } | null;
  question: string | null;
  answer: string;
  /** ask: the session a follow-up question continues. */
  sessionId: string | null;
  /** Guidelines Claude had: in the prompt, and listed for it to read. */
  guidelines: { inline: string[]; indexed: number };
  /** review: what it covered, once it is done. */
  report: CoReview | null;
  /** review: how far it is while it runs: parts finished, changed files read. */
  progress?: { parts: number; done: number; read: number; files: number } | null;
};

/** The live stream while the agent works. */
export type AgentEvent =
  | { type: "run"; run: AgentRun }
  | { type: "job"; job: Job }
  | { type: "delta"; text: string }
  | { type: "text"; text: string }
  | { type: "tool"; tool: string; target: string }
  /** Settings saved elsewhere (another tab, another repo's nit): they're shared, so take them. */
  | { type: "settings"; prefs: Prefs; theme: unknown }
  /** Which nit serves the page, said when it connects: a page from another build reloads. */
  | { type: "hello"; version: string; build: string }
  /** A newer nit is out; `install` says how this one was installed. */
  | {
      type: "update";
      current: string;
      latest: string;
      install: "binary" | "brew" | "source";
      /** nit is set to install updates itself (which only a `binary` install does). */
      auto: boolean;
    }
  /** How an update from the page is going: `done` of `total` bytes while downloading. */
  | {
      type: "update-progress";
      stage: "start" | "download" | "install" | "brew" | "brew-download" | "restart";
      done: number;
      total: number;
      /** When the update began (ms): the same in every step. */
      since: number;
    }
  /** The update didn't happen; the running nit is as it was. */
  | { type: "update-failed"; reason: string }
  /** A notification the system can't show: an open tab shows it with the browser's own, if allowed. */
  | { type: "notify"; title: string; body: string; to: string }
  /** The code under review changed since the page loaded it: a marker (your coding agent's, once it answers, is brought in). */
  | ({ type: "stale" } & CodeChange)
  /** config.toml was read again with a different result: Settings asks for its listing again. */
  | { type: "config" }
  /** Files marked viewed or not, in this page, another of the same review, or on GitHub. */
  | { type: "viewed"; paths: string[]; viewed: boolean }
  /** GitHub refused your viewed marks, and why. */
  | { type: "viewed-refused"; reason: string }
  /** Drafts were added or answered outside the page: an agent's comments, or its replies. */
  | { type: "drafts"; drafts: Draft[] }
  | ({ type: "desk" } & Desk)
  /** The pull request's conversation, state or checks changed: its new state. */
  | { type: "github"; github: GitHubState };

/** Ranges to highlight by 1-based line number, each [start column, length]. */
export type Spans = Record<number, [number, number][]>;
/**
 * A change that alters nothing a reader needs: `layout` moved line breaks or spaces, `commas`
 * also added or dropped a trailing comma, `imports` put the same import lines in another order.
 */
export type Noise = "layout" | "commas" | "imports";
/** `noise` has, for each hunk, one entry per change in it: what kind of noise it is, or null for a real change. */
/** A block of code that moved: its lines (1-based, inclusive) before and after. */
export type Move = { old: [number, number]; new: [number, number] };
/** One declaration the change touches that lines outside the change still use. */
export type ImpactSymbol = {
  path: string;
  name: string;
  kind: string;
  line: number;
  /** It was there before the change and isn't now. */
  removed: boolean;
  /** Uses on lines the change doesn't touch, and the files they are in. */
  uses: number;
  files: number;
  /** Another declaration has this name: some of the uses may be its own. */
  ambiguous: boolean;
  /** A SQL declaration's uses: lines of SQL and string literals that name it. */
  byString?: boolean;
  /** What changed: signature, returns, throws, literal, body. A body change's uses aren't listed. */
  change?: ("signature" | "returns" | "throws" | "literal" | "body")[];
  /** For a changed thrown value or string, what reads it: each value and its lines. */
  readers?: { what: string; uses: number; places: Location[] }[];
  places: Location[];
};

/** `/api/impact`: what the change can break (`code/navigate/impact.rs`). */
export type Impact = {
  symbols: ImpactSymbol[];
  uses: number;
  files: number;
  truncated: boolean;
  /** False while a language server that will answer is still reading the project. */
  settled?: boolean;
  /** Calls the change replaced in several places that lines it didn't touch still make. */
  oldForms?: { old: string; new: string; replaced: number; left: number; places: Location[] }[];
};

/** How much a change asks of its reviewer (`nit-code`, `rating.rs`): an effort level, and the risks beside it. */
export type RatingLevel = "quick" | "light" | "medium" | "heavy";
export type RatingRisk =
  /** A declaration whose shape changed, or that was removed, still used outside the change. */
  | { kind: "callers"; name: string; path: string; line: number; removed: boolean; uses: number; others: number }
  /** A migration dated before the base's newest. */
  | { kind: "backdated"; path: string; newest: string }
  /** Changed declarations no test uses, in the change or outside it: the first, and how many. */
  | { kind: "untested"; name: string; path: string; line: number; count: number }
  /** What a co-review found and nit checked, not dismissed: the first finding's opening sentence, and how many. */
  | { kind: "found"; said: string; path: string; line: number; side: Side; count: number };
export type Rating = {
  level: RatingLevel;
  /** What the level is worked out from. The page says the level, never a time: reading pace varies too much. */
  minutes: number;
  /** Lines of code to read, and the files they are in. */
  read: number;
  files: number;
  /** Every changed line; then what is set aside or weighs less. */
  total: number;
  tests: number;
  docs: number;
  reformatted: number;
  generated: number;
  /** The parts of the codebase the code to read is in, the most lines first. */
  areas: string[];
  risks: RatingRisk[];
  /** Each file the risks are in: places its declarations reach, of them how many no test uses, a backdated migration. Absent in a rating kept by an older nit. */
  atRisk?: { path: string; uses: number; untested: number; backdated: boolean }[];
};

/** `/api/introduced`: the errors the change introduces, by the language servers. */
export type Introduced = {
  /** Each on a line the change touched (`changed`) or at a use of a name it changed (`use`). */
  errors?: {
    path: string;
    line: number;
    message: string;
    code: string | null;
    rule: "changed" | "use";
    name?: string;
  }[];
  /** Errors in these files that are neither: not counted as the change's. */
  other?: number;
  /** Files the servers said nothing on in time: not clean, unknown. */
  unanswered?: string[];
  answered?: number;
  /** Servers loading, off, or that couldn't answer. */
  notes?: string[];
  /** Why the checkout can't be judged (its packages aren't installed): then nothing else is said. */
  cantTell?: string;
  /** With `cantTell`, the reason alone in words ("Packages aren't installed here, …"). */
  reason?: string;
  /** With `cantTell` for missing packages, the command that installs the checkout's own. */
  install?: string;
};

/** `/api/merge`: how the review's base stands against it (`repo/merge.rs`). */
export type MergeCheck = {
  base: string;
  /** Commits the base has that the branch doesn't. */
  behind: number;
  /** The files a merge would conflict in; null when git can't say. */
  conflicts: { path: string; regions: number }[] | null;
  /** New lines that name what the base removed or changed; null when the base hasn't moved. */
  breaks: Impact | null;
};

/** A commit: a side of the operation, or the last change to a file on it. */
export type ConflictSide = { name: string; commit: string; author: string; subject: string };

/** `/api/conflicts`: what git stopped in, and the paths it left unmerged (`repo/resolve.rs`). */
export type Conflicts = {
  operation: { kind: "merge" | "rebase" | "cherry-pick" | "revert"; ours: ConflictSide; theirs: ConflictSide } | null;
  /**
   * `regions` is null for a path with no text to merge; `resolved` ones nit can put back. A
   * `generated` file is one a tool writes: it is listed last and never merged. `made` says
   * where one stands after a side was taken: stale until the tool makes it again, unstaged
   * once it has, then done.
   */
  files: {
    path: string;
    kind: string;
    regions: number | null;
    resolved: boolean;
    generated: boolean;
    made: "stale" | "unstaged" | "done" | null;
  }[];
};

/** A run of a merged file: lines the merge settles, or lines each side changed its own way. */
export type ConflictChunk =
  | { same: string }
  /** `lines`: where the region starts (1-based) in the base, in ours and in theirs. */
  | {
      base: string;
      ours: string;
      theirs: string;
      lines: [number, number, number];
      /** What a rule resolves it to, when one applies: same, reformat, apart or entries. */
      rule: { name: string; text: string } | null;
    };

/** `/api/conflicts/file`: one unmerged path. `chunks` is null when a side is missing or binary. */
export type ConflictFile = {
  path: string;
  kind: string;
  chunks: ConflictChunk[] | null;
  /** A tool writes this file: its chunks are null, and it takes a side whole. */
  generated: boolean;
  /**
   * Set when the file's own history says a tool writes it, though nothing calls it generated:
   * of its last `merges` merges that changed it on both sides, `novel` committed lines neither
   * side had. A guess, for the reader to confirm.
   */
  remade: { merges: number; novel: number } | null;
  /** The working file as read: sent back with a write, which is refused if it changed. */
  seen: string;
  /** The last commit that changed the path on each side: ours, theirs. */
  last: [ConflictSide | null, ConflictSide | null];
};

/** `/api/conflicts/check`: what code can tell is wrong with a result. */
export type ConflictChecks = { syntax: number | null; duplicates: string[] };

export type TokenDiff = {
  additions: Spans;
  deletions: Spans;
  noise: (Noise | null)[][];
  /** Blocks that moved from one place in the file to another. */
  moves: Move[];
};
