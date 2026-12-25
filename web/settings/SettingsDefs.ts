import type { ServiceAccessor } from "../platform/instantiation";
import { ILayoutService } from "../platform/layoutService";
import { IPreferencesService } from "../platform/preferencesService";
import type { State, Style } from "../platform/state";
import { DEFAULT_PREFS, type Prefs } from "../platform/types";

/**
 * Settings as data. A row in Settings is drawn from one of these: its name, what to say about it,
 * its control, its default, and how it reads and writes. A list from the server's description of
 * the config file can replace the table below.
 */

export type Value = string | number | boolean;
export type Option = { value: string; label: string };
export type Control =
  | { type: "segmented"; options: Option[] }
  | { type: "select"; options: Option[] }
  | { type: "switch" }
  | { type: "stepper"; min: number; max: number; step: number; unit: string }
  | { type: "text"; placeholder: string };

export type Def = {
  label: string;
  /** Said in the row's popover, only where the control doesn't say it. */
  doc?: string;
  /** What is too long for that line: said in a popover by the name. */
  more?: string;
  /** The key that changes it in a review. */
  keys?: string;
  /**
   * The setting's key in `~/.config/nit/config.toml`, once the server names them. "Changed" and
   * "reset" will then mean the key being in the file; until then they compare with `default`.
   */
  configKey?: string;
  /** Kept in your preferences: a save the server refuses is said by this name. */
  pref?: keyof Prefs;
  /** How a value outside the control's own options reads, when the file holds one. */
  say?: (v: Value) => string;
  /** Words a search finds it by, besides its name. */
  find?: string;
  control: Control;
  default: Value;
  get: (s: State) => Value;
  /** Changes it; handed the services, since a row is data and can't ask for them itself. */
  set: (v: Value, services: ServiceAccessor) => void;
};

/** Saves preferences through the preferences service: each on its own, a refusal shown by its row. */
const savePreferences = (services: ServiceAccessor, patch: Partial<Prefs>) =>
  services.get(IPreferencesService).updatePreferences(patch);

/** A setting kept in your preferences. */
const pref = <K extends keyof Prefs>(
  k: K,
  configKey: string,
  d: Pick<Def, "label" | "doc" | "more" | "keys" | "find" | "control">,
): Def => ({
  ...d,
  configKey,
  pref: k,
  default: DEFAULT_PREFS[k],
  get: (s) => s.prefs[k],
  set: (v, services) => savePreferences(services, { [k]: v } as Partial<Prefs>),
});

const options = (...pairs: [value: string, label: string][]) => pairs.map(([value, label]) => ({ value, label }));
const SWITCH = { type: "switch" } as const;

/** How often GitHub can be asked, in seconds; 0 is never. The file takes any number up to 600. */
const POLL = [0, 15, 30, 60, 120, 300, 600];
/** Seconds as the list says them: "Off", "30 s", "2 min". */
export const every = (n: number) => (n === 0 ? "Off" : n % 60 === 0 ? `${n / 60} min` : `${n} s`);

export const SETTINGS = {
  fontSize: pref("fontSize", "appearance.code-size", {
    label: "Code size",
    find: "font text zoom",
    control: { type: "stepper", min: 11, max: 16, step: 0.5, unit: "px" },
  }),
  layout: {
    label: "Layout",
    configKey: "diff.layout",
    keys: "s",
    find: "split unified side by side",
    control: { type: "segmented", options: options(["split", "Split"], ["unified", "Unified"]) },
    default: "split",
    get: (s) => s.style,
    set: (v, services) => services.get(ILayoutService).setDiffStyle(v as Style),
  },
  inlineChanges: pref("inlineChanges", "diff.inline-changes", {
    label: "Inline changes",
    doc: "What a changed line marks inside it: syntax tokens, words or characters.",
    find: "word char syntax highlight",
    control: {
      type: "select",
      options: options(["syntax", "Syntax"], ["word", "Words"], ["char", "Characters"], ["none", "Off"]),
    },
  }),
  indicators: pref("indicators", "diff.line-markers", {
    label: "Line markers",
    find: "gutter bars plus minus indicators",
    control: { type: "segmented", options: options(["bars", "Bars"], ["classic", "+ −"], ["none", "None"]) },
  }),
  wrap: pref("wrap", "appearance.wrap", { label: "Wrap long lines", find: "overflow scroll", control: SWITCH }),
  reviewer: pref("reviewer", "ai.reviewer", {
    label: "Run AI with",
    doc: "What answers questions, orders the files, co-reviews and applies comments.",
    find: "reviewer provider subscription api key account sign in",
    // Settings draws this one itself: its list also holds the agents found on this machine.
    control: {
      type: "select",
      options: options(
        ["auto", "Default"],
        ["nit", "API key"],
        ["claude", "Claude Code"],
        ["codex", "Codex"],
        ["acp", "Another agent"],
      ),
    },
  }),
  nitProvider: pref("nitProvider", "ai.nit.provider", {
    label: "Provider",
    doc: "Whose API nit calls, on the key saved here. Automatic is the first saved: Anthropic, then OpenAI, then a model server.",
    find: "anthropic openai openrouter ollama lm studio compatible api",
    control: {
      type: "select",
      options: options(
        ["auto", "Automatic"],
        ["anthropic", "Anthropic"],
        ["openai", "OpenAI"],
        ["compatible", "A model server"],
      ),
    },
  }),
  nitModel: pref("nitModel", "ai.nit.model", {
    label: "Model",
    doc: "As the provider names it. Empty is the provider's default on Anthropic; OpenAI and another server need one named.",
    find: "claude opus sonnet haiku gpt qwen llama",
    control: { type: "text", placeholder: "The provider's name for it" },
  }),
  nitUrl: pref("nitUrl", "ai.nit.url", {
    label: "Model server",
    doc: "Any server that speaks OpenAI's chat API.",
    more: "Up to its version: Ollama (http://localhost:11434/v1), LM Studio (http://localhost:1234/v1), OpenRouter (https://openrouter.ai/api/v1).",
    find: "openai compatible url address ollama lm studio openrouter local",
    control: { type: "text", placeholder: "http://localhost:11434/v1" },
  }),
  nitEffort: pref("nitEffort", "ai.nit.effort", {
    label: "Effort",
    doc: "Where the provider has a say. Default is the provider's own.",
    find: "thinking reasoning",
    control: {
      type: "select",
      options: options(
        ["default", "Default"],
        ["low", "Low"],
        ["medium", "Medium"],
        ["high", "High"],
        ["xhigh", "Extra high"],
        ["max", "Max"],
      ),
    },
  }),
  nits: pref("nits", "ai.nits", {
    label: "Nitpicks in co-review",
    doc: "At most two in a review.",
    control: SWITCH,
  }),
  guided: pref("guided", "diff.guide-order", {
    label: "Follow the reading order",
    doc: "Once AI has suggested an order, list the files in it.",
    find: "guide reading order files list sort",
    control: SWITCH,
  }),
  auth: pref("auth", "ai.claude.sign-in", {
    label: "Sign in with",
    find: "login account api key",
    control: { type: "segmented", options: options(["login", "Account"], ["apiKey", "API key"]) },
  }),
  model: pref("model", "ai.claude.model", {
    label: "Model",
    doc: "As Claude Code names it. Default is its own choice.",
    control: { type: "text", placeholder: "default" },
  }),
  effort: pref("effort", "ai.claude.effort", {
    label: "Effort",
    find: "thinking reasoning",
    control: {
      type: "select",
      options: options(
        ["default", "Default"],
        ["low", "Low"],
        ["medium", "Medium"],
        ["high", "High"],
        ["xhigh", "Extra high"],
        ["max", "Max"],
      ),
    },
  }),
  acpCommand: pref("acpCommand", "ai.acp.command", {
    label: "Command",
    doc: "What starts your agent in ACP mode, for one nit doesn't list by name.",
    find: "acp agent client protocol custom",
    control: { type: "text", placeholder: "my-agent --acp" },
  }),
  codexAuth: pref("codexAuth", "ai.codex.sign-in", {
    label: "Sign in with",
    find: "login chatgpt api key",
    control: { type: "segmented", options: options(["login", "ChatGPT"], ["apiKey", "API key"]) },
  }),
  codexModel: pref("codexModel", "ai.codex.model", {
    label: "Model",
    doc: "A Codex model name. Empty is Codex's own default.",
    control: { type: "text", placeholder: "Default" },
  }),
  codexEffort: pref("codexEffort", "ai.codex.effort", {
    label: "Reasoning",
    find: "effort thinking",
    control: {
      type: "select",
      options: options(
        ["default", "Default"],
        ["low", "Low"],
        ["medium", "Medium"],
        ["high", "High"],
        ["xhigh", "Extra high"],
      ),
    },
  }),
  pollSeconds: {
    ...pref("pollSeconds", "github.poll-seconds", {
      label: "Check for changes",
      doc: "How often nit asks GitHub for new reviews, comments and checks on the pull request. Off never asks.",
      find: "github poll interval refresh seconds",
      control: { type: "select", options: POLL.map((n) => ({ value: String(n), label: every(n) })) },
    }),
    // The file holds seconds as a number; the list holds them as its options' names.
    get: (s) => String(s.prefs.pollSeconds),
    set: (v, services) => savePreferences(services, { pollSeconds: Number(v) }),
    default: String(DEFAULT_PREFS.pollSeconds),
    say: (v) => every(Number(v)),
  },
  syncViewed: pref("syncViewed", "github.sync-viewed", {
    label: "Sync viewed files",
    doc: "A file you mark viewed is marked on the pull request too, and the other way round. Only you see it.",
    find: "github mark viewed sync checkbox",
    control: SWITCH,
  }),
} satisfies Record<string, Def>;

/** Kinds of change a diff can leave out. `id` names the example drawn for it (SettingsPreview). */
export const NOISE = [
  {
    id: "space",
    key: "hideWhitespace",
    config: "whitespace",
    label: "Whitespace",
    doc: "Indentation and spacing, nothing else.",
  },
  {
    id: "layout",
    key: "hideLayout",
    config: "line-breaks",
    label: "Line breaks",
    doc: "The same code over more or fewer lines.",
  },
  {
    id: "commas",
    key: "hideTrailingCommas",
    config: "trailing-commas",
    label: "Trailing commas",
    doc: "A comma added or dropped as lines moved.",
  },
  {
    id: "imports",
    key: "hideImportOrder",
    config: "import-order",
    label: "Import order",
    doc: "The same imports in another order.",
  },
] as const;

/** Kinds of file the file list sets aside. */
const ASIDE = [
  {
    key: "hideGenerated",
    config: "generated",
    label: "Generated files",
    doc: "Lock files, builds and code marked as generated.",
  },
  { key: "hideTests", config: "tests", label: "Tests" },
  { key: "hideDocs", config: "docs", label: "Docs" },
  {
    key: "hideViewed",
    config: "viewed",
    label: "Viewed files",
    doc: "A file leaves the list once you mark it viewed.",
  },
] as const;

const hide = (n: { key: keyof Prefs; config: string; label: string; doc?: string }) =>
  pref(n.key, `diff.hide.${n.config}`, { label: n.label, doc: n.doc, find: "hide leave out noise", control: SWITCH });
export const LEAVE_OUT: { id: string; def: Def }[] = NOISE.map((n) => ({ id: n.id, def: hide(n) }));
export const SET_ASIDE: Def[] = ASIDE.map(hide);

type ReadingPreset = Pick<Prefs, "inlineChanges" | (typeof NOISE)[number]["key"]>;
const hideAll = (on: boolean) =>
  Object.fromEntries(NOISE.map((n) => [n.key, on])) as Omit<ReadingPreset, "inlineChanges">;

/** Starting points for how the diff reads. Changing any one of their settings after leaves none chosen. */
export const PRESETS: { value: string; label: string; set: ReadingPreset }[] = [
  { value: "everything", label: "Everything", set: { inlineChanges: "syntax", ...hideAll(false) } },
  { value: "focused", label: "Focused", set: { inlineChanges: "syntax", ...hideAll(true) } },
  { value: "plain", label: "As git shows it", set: { inlineChanges: "word", ...hideAll(false) } },
];
export const presetOf = (p: Prefs) =>
  PRESETS.find((x) => (Object.keys(x.set) as (keyof ReadingPreset)[]).every((k) => p[k] === x.set[k]))?.value ??
  "custom";
