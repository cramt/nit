import { Popover } from "@base-ui/react/popover";
import { Select as BaseSelect } from "@base-ui/react/select";
import { Toggle } from "@base-ui/react/toggle";
import { ToggleGroup } from "@base-ui/react/toggle-group";
import { createContext, type ReactNode, use, useEffect, useLayoutEffect, useRef, useState } from "react";
import { disposableTimeout } from "../base/async";
import { api } from "../platform/api";
import { IClipboardService } from "../platform/clipboardService";
import { isUnreachable, reasonOf } from "../platform/errors";
import { type Refusal, usePreferenceRefusal } from "../platform/preferencesService";
import { IReviewService } from "../platform/reviewService";
import { useStore } from "../platform/state";
import { useService, useServices } from "../platform/useService";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import { Check, InfoCircle, NavArrowDown, Refresh, Undo, WarningTriangle } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { MENU_ITEM, POPUP } from "../ui/Menu";
import { Skeleton } from "../ui/Spinner";
import { Switch } from "../ui/Switch";
import { refreshConfig, resetKey, useEntry } from "./SettingsConfig";
import type { Def, Option, Value } from "./SettingsDefs";

/**
 * What Settings is built from: the page, section, card and row it is laid out in, and the controls
 * a row holds. A page's title and a section's heading start at the left edge of the cards under
 * them, and what sits at their right ends at the cards' right edge. The column is
 * 640px wide, with 13px/500 names and a 12px line under each saying what the setting does;
 * controls and radii are the page's own scale.
 */

/** What's typed in the search, lower-cased; and where a row sits, which a search matches too. */
export const Find = createContext("");
const Where = createContext("");

const FIELD =
  "h-7 min-w-0 rounded-control bg-field px-2.5 text-body text-ink inset-ring inset-ring-line outline-none transition placeholder:text-ink-3 focus:bg-transparent focus:shadow-focus-field";

// ---------- layout

/** One page of Settings. While searching, every page is drawn and the ones with no match are hidden. */
export function Page({
  title,
  about,
  mark,
  action,
  children,
}: {
  title: string;
  /** One line under the title: what the page's settings are for. */
  about?: string;
  /** Drawn before the title: nit's logo, on the page that is about nit itself. */
  mark?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}) {
  const find = use(Find);
  return (
    <div data-page className="flex flex-col gap-10 [&:not(:has([data-row]))]:hidden">
      {find ? (
        <h2 className="-mb-7 text-caption font-medium text-ink-3">{title}</h2>
      ) : (
        // The action drops under the words where the window leaves them less than a line's room.
        <header className="-mb-2 flex min-w-0 flex-wrap items-end gap-x-3 gap-y-2">
          {mark ? <span className="shrink-0 self-center">{mark}</span> : null}
          <div className="min-w-[min(100%,18rem)] flex-1">
            <h1 className="truncate text-display font-semibold text-ink">{title}</h1>
            {about ? <p className="text-body text-pretty text-ink-2">{about}</p> : null}
          </div>
          {action}
        </header>
      )}
      <Where value={title}>{children}</Where>
    </div>
  );
}

/**
 * Cards under one heading. The heading is a label, the size of a row's name and a weight heavier,
 * so the page's title is the only large type on the page. Hidden when a search leaves it no row.
 */
export function Section({
  title,
  about,
  action,
  children,
}: {
  title?: string;
  about?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}) {
  const where = use(Where);
  return (
    <section className="flex flex-col gap-2 [&:not(:has([data-row]))]:hidden">
      {title || about ? (
        <header className="flex min-h-7 items-end gap-3 pb-1">
          <div className="min-w-0 flex-1">
            {title ? <h3 className="truncate text-body font-semibold text-ink">{title}</h3> : null}
            {about ? <p className="truncate text-caption text-ink-2">{about}</p> : null}
          </div>
          {action}
        </header>
      ) : null}
      <Where value={`${where} ${title ?? ""}`}>{children}</Where>
    </section>
  );
}

/** Rows on one surface, a hairline between them. */
export function Card({ children }: { children: ReactNode }) {
  return (
    <div className="rounded-card bg-surface shadow-raised [&:not(:has([data-row]))]:hidden [&>[data-row]+[data-row]]:before:block">
      {children}
    </div>
  );
}

/** What a row keeps behind a mark by its name: an example of what it changes, or what is wrong with it. */
function About({
  label,
  doc,
  example,
  problem = false,
}: {
  label: string;
  doc?: string;
  example?: ReactNode;
  /** What it says is something wrong: a warning mark, in red. */
  problem?: boolean;
}) {
  return (
    <Popover.Root>
      <Popover.Trigger
        openOnHover
        delay={150}
        closeDelay={80}
        aria-label={problem ? `Problem with ${label}` : `About ${label}`}
        className={`flex size-5 shrink-0 items-center justify-center rounded-chip ${
          problem ? "text-red" : "text-ink-3 data-popup-open:text-ink hover:text-ink"
        }`}
      >
        {problem ? <WarningTriangle width={14} height={14} /> : <InfoCircle width={14} height={14} />}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner side="bottom" align="start" sideOffset={6} collisionPadding={12} className="z-[60]">
          <Popover.Popup
            className={`${POPUP} ${example ? "w-[min(400px,calc(100vw-24px))] p-2" : "max-w-[280px] px-2.5 py-2"}`}
          >
            {doc ? <p className={`text-caption text-ink-2 ${example ? "px-1 pt-0.5 pb-2" : ""}`}>{doc}</p> : null}
            {example}
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}

/**
 * One setting: its name at the left with a line under it saying what it does, its control at the
 * right. A value changed from its default has a dot by its name and a reset that shows on hover or
 * focus. `hint` is a line of its own, kept for what the person has to do next. The row leaves the
 * page when a search misses it.
 */
export function Row({
  label,
  doc,
  more,
  example,
  keys,
  meta,
  configKey,
  error,
  failed,
  find = "",
  hint,
  wide = false,
  changed = false,
  onReset,
  children,
}: {
  label: string;
  doc?: string;
  /** What is too long for the line under the name: said in a popover by it. */
  more?: string;
  example?: ReactNode;
  keys?: string;
  /** A fact about the thing named, small and after the name: a version. */
  meta?: string;
  /** The setting's key in config.toml: shown on hover or focus, copied on click. */
  configKey?: string;
  /** What config.toml has wrong for this setting: a red mark by the name, the words in its popover. */
  error?: string;
  /**
   * A change nit didn't save: said in red where the line under the name is, with Try again,
   * until a save goes through.
   */
  failed?: { said: string; retry: () => void };
  find?: string;
  hint?: ReactNode;
  /** The control is a field that takes the room there is. */
  wide?: boolean;
  changed?: boolean;
  onReset?: () => void;
  children: ReactNode;
}) {
  const clipboard = useService(IClipboardService);
  const query = use(Find);
  const where = use(Where);
  if (query && !`${where} ${label} ${doc ?? ""} ${more ?? ""} ${find} ${configKey ?? ""}`.toLowerCase().includes(query))
    return null;
  return (
    <div
      data-row
      className={`group/row relative flex min-h-12 items-center gap-4 px-4 py-2.5 before:absolute before:inset-x-4 before:top-0 before:hidden before:h-px before:bg-line ${
        // In a phone's width a field goes under its name, at the row's full width.
        wide ? "@max-[520px]/settings:flex-col @max-[520px]/settings:items-stretch @max-[520px]/settings:gap-2" : ""
      }`}
    >
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="flex min-w-0 items-center gap-1.5">
          <span className="shrink-0 text-body font-medium text-ink">{label}</span>
          {changed ? (
            <span className="size-1.5 shrink-0 rounded-full bg-accent">
              <span className="sr-only">Changed from the default</span>
            </span>
          ) : null}
          {keys ? <Kbd k={keys} /> : null}
          {meta ? <span className="shrink-0 font-mono text-micro text-ink-3 tabular-nums">{meta}</span> : null}
          {error ? <About label={label} doc={error} problem /> : null}
          {example ? (
            <About label={label} doc={more} example={example} />
          ) : more ? (
            <About label={label} doc={more} />
          ) : null}
          {configKey ? (
            <button
              type="button"
              title="Copy the config key"
              onClick={() => clipboard.copy(configKey, "the config key")}
              className="min-w-0 truncate font-mono text-micro text-ink-3 opacity-0 group-focus-within/row:opacity-100 group-hover/row:opacity-100"
            >
              {configKey}
            </button>
          ) : null}
        </div>
        {failed ? (
          <p role="alert" className="text-caption text-pretty text-red-ink">
            {failed.said}{" "}
            <button
              type="button"
              onClick={failed.retry}
              className="text-ink underline decoration-line-strong underline-offset-3 hover:decoration-ink"
            >
              Try again
            </button>
          </p>
        ) : doc ? (
          <p className="text-caption text-pretty text-ink-2">{doc}</p>
        ) : null}
        {hint ? <div className="truncate text-caption text-ink-2">{hint}</div> : null}
      </div>
      {changed && onReset ? (
        <span className="-mr-1 shrink-0 opacity-0 group-focus-within/row:opacity-100 group-hover/row:opacity-100">
          <IconButton label="Reset to default" side="top" onClick={onReset}>
            <Undo width={14} height={14} />
          </IconButton>
        </span>
      ) : null}
      {/* Every field is one width, so the fields of a card line up whatever their rows are called. */}
      <div
        className={
          wide
            ? "w-70 max-w-[55%] shrink-0 @max-[520px]/settings:w-full @max-[520px]/settings:max-w-none"
            : "flex shrink-0 items-center gap-1"
        }
      >
        {children}
      </div>
    </div>
  );
}

/**
 * Your own patterns for what counts as this kind of file (`files.*` in config.toml): a small
 * mark by the switch with how many there are, opening a field with one pattern a line. Saved
 * once, when the field closes. Patterns nit refuses keep the field open with the reason under
 * them; Esc then drops the change.
 */
export function Patterns({ label, configKey }: { label: string; configKey: string }) {
  const review = useService(IReviewService);
  const entry = useEntry(configKey);
  const saved = Array.isArray(entry?.value) ? (entry.value as string[]) : [];
  const [open, setOpen] = useState(false);
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string>();
  // While the patterns are on their way the field holds still: what is typed then would be dropped.
  const [saving, setSaving] = useState(false);
  if (!entry) return null;
  const drop = () => {
    setText(null);
    setError(undefined);
    setOpen(false);
  };
  const save = async () => {
    if (text === null) return setOpen(false);
    const lines = text
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean);
    if (lines.join("\n") === saved.join("\n")) return drop();
    if (saving) return;
    setSaving(true);
    await api
      .setConfig(configKey, lines.length ? lines : null)
      .then(() => {
        drop();
        refreshConfig();
        void review.loadReview(); // the list sets aside other files now
      })
      .catch((e) => setError(e instanceof Error ? e.message : "nit didn't take these patterns."))
      .finally(() => setSaving(false));
  };
  return (
    <Popover.Root
      open={open}
      onOpenChange={(next, details) => {
        if (next) return setOpen(true);
        if (error && details.reason === "escape-key") return drop();
        void save();
      }}
    >
      <Popover.Trigger
        aria-label={`Your patterns for ${label.toLowerCase()}: ${saved.length}`}
        className={`mr-1 flex h-6 min-w-6 shrink-0 items-center justify-center gap-1 rounded-chip px-1.5 font-mono text-caption tabular-nums transition-colors data-popup-open:bg-selected data-popup-open:text-ink hover:bg-hover hover:text-ink ${
          saved.length ? "text-ink-2" : "text-ink-3"
        }`}
      >
        <span aria-hidden>*</span>
        {saved.length ? <span aria-hidden>{saved.length}</span> : null}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner side="bottom" align="end" sideOffset={6} collisionPadding={12} className="z-[60]">
          <Popover.Popup className={`${POPUP} w-[280px] p-2`}>
            <textarea
              aria-label={`Patterns for ${label.toLowerCase()}, one a line`}
              rows={4}
              spellCheck={false}
              readOnly={saving}
              aria-busy={saving || undefined}
              value={text ?? saved.join("\n")}
              placeholder={"dist/**\n*.pb.go"}
              onChange={(e) => setText(e.target.value)}
              className={`block w-full resize-none rounded-control bg-inset px-2 py-1.5 font-mono text-caption text-ink inset-ring inset-ring-line placeholder:text-ink-3`}
            />
            <p
              className={`px-1 pt-1.5 text-caption leading-4 ${error ? "text-red" : "text-ink-3"}`}
              role={error ? "alert" : undefined}
            >
              {saving
                ? "Saving…"
                : error
                  ? `${error.replace(/\.?$/, ".")} Esc drops the change.`
                  : "One a line, as in .gitignore"}
            </p>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}

/** How a value reads in words: an option's label, On or Off, a size with its unit. */
function sayValue(def: Def, v: Value): string {
  const c = def.control;
  if (c.type === "segmented" || c.type === "select")
    return c.options.find((o) => o.value === v)?.label ?? def.say?.(v) ?? String(v);
  if (c.type === "switch") return v ? "On" : "Off";
  if (c.type === "stepper") return `${v} ${c.unit}`;
  return def.say?.(v) ?? (String(v) || "Empty");
}

/** A refused save, in a line: "High wasn't saved: config.toml is read-only." */
const notSaved = (def: Def, { reason, sent }: Refusal) =>
  `${sayValue(def, sent as Value)} wasn't saved: ${reason.replace(/\.?$/, ".")}`;

/** A setting drawn from its definition. */
export function Setting({ def, example, before }: { def: Def; example?: ReactNode; before?: ReactNode }) {
  const services = useServices();
  const value = useStore(def.get);
  // Changed and reset follow the file when the server lists it: changed is what the file says
  // (or the value just set here, before the file is read again), and reset takes the key out.
  const entry = useEntry(def.configKey);
  const refused = usePreferenceRefusal(def.pref);
  const [resetRefused, setResetRefused] = useState<string | null>(null);
  const reset = async () => {
    if (!entry || !def.configKey) return def.set(def.default, services);
    try {
      await resetKey(def.configKey);
      setResetRefused(null);
      // The default applies here through the definition, whatever kind it is: the server's push
      // carries preferences and the theme only, and a default it is sent isn't written to the file.
      def.set(def.default, services);
    } catch (e) {
      setResetRefused(e instanceof Error ? e.message : "nit didn't answer.");
    }
  };
  const failed = refused
    ? { said: notSaved(def, refused), retry: () => def.set(refused.sent as Value, services) }
    : resetRefused
      ? { said: `Not reset: ${resetRefused.replace(/\.?$/, ".")}`, retry: () => void reset() }
      : undefined;
  return (
    <Row
      label={def.label}
      doc={def.doc}
      more={def.more}
      example={example}
      keys={def.keys}
      configKey={def.configKey}
      error={entry?.error}
      failed={failed}
      find={def.find}
      changed={value !== def.default || !!entry?.changed}
      onReset={() => void reset()}
    >
      {before}
      <Control def={def} value={value} />
    </Row>
  );
}

function Control({ def, value }: { def: Def; value: Value }) {
  const services = useServices();
  const set = (v: Value) => def.set(v, services);
  const c = def.control;
  if (c.type === "segmented")
    return <Segmented label={def.label} value={String(value)} options={c.options} onChange={set} />;
  if (c.type === "select") {
    // A value written in the file by hand that the list doesn't offer is listed too, as it is.
    const options = c.options.some((o) => o.value === String(value))
      ? c.options
      : [...c.options, { value: String(value), label: def.say?.(value) ?? String(value) }];
    return <Select label={def.label} value={String(value)} options={options} onChange={set} />;
  }
  if (c.type === "switch") return <Switch label={def.label} on={value === true} onChange={set} />;
  if (c.type === "stepper") return <Stepper label={def.label} value={Number(value)} {...c} onChange={set} />;
  return (
    <TextField label={def.label} value={String(value)} placeholder={c.placeholder} onSave={set} width="w-[180px]" />
  );
}

/**
 * A preview that sits at the foot of a card, under the rows that change it, between the same two
 * edges as their names and controls. Not drawn while searching.
 */
export function Example({ children }: { children: ReactNode }) {
  return use(Find) ? null : <div className="px-4 pt-1 pb-4">{children}</div>;
}

/** Rows whose answer isn't in yet, drawn at the size they will have. */
export function Pending({ labels }: { labels: string[] }) {
  return (
    <Card>
      {labels.map((l) => (
        <Row key={l} label={l}>
          <output aria-label="Loading">
            <Skeleton className="w-28" />
          </output>
        </Row>
      ))}
    </Card>
  );
}

// ---------- controls

/** A dropdown, drawn as a field like every other control in a row. `bare` leaves the field to a group it sits in. */
export function Select<T extends string>({
  value,
  options,
  onChange,
  label,
  width = "",
  prefix,
  bare = false,
}: {
  value: T;
  options: readonly Option[];
  onChange: (v: T) => void;
  label: string;
  width?: string;
  /** A word before the value, where no row names the dropdown. */
  prefix?: string;
  bare?: boolean;
}) {
  const shown = options.find((o) => o.value === value)?.label ?? value;
  return (
    <BaseSelect.Root items={options} value={value} onValueChange={(v) => v && onChange(v as T)}>
      <BaseSelect.Trigger
        aria-label={label}
        className={`flex h-7 ${width} min-w-0 items-center gap-1.5 rounded-control pr-2 pl-2.5 text-left text-body text-ink transition-colors data-popup-open:bg-selected hover:bg-hover ${
          bare ? "" : "bg-field inset-ring inset-ring-line"
        }`}
      >
        {prefix ? <span className="shrink-0 text-ink-3">{prefix}</span> : null}
        <BaseSelect.Value className="min-w-0 flex-1 truncate">{() => shown}</BaseSelect.Value>
        <BaseSelect.Icon className="shrink-0 text-ink-3">
          <NavArrowDown width={14} height={14} />
        </BaseSelect.Icon>
      </BaseSelect.Trigger>
      <BaseSelect.Portal>
        <BaseSelect.Positioner
          align="end"
          sideOffset={4}
          collisionPadding={8}
          className="z-[60] outline-none"
          alignItemWithTrigger={false}
        >
          <BaseSelect.Popup
            className={`[view-transition-name:nit-select] max-h-[min(340px,var(--available-height))] min-w-[max(140px,var(--anchor-width))] overflow-y-auto p-1 ${POPUP}`}
          >
            <BaseSelect.List>
              {options.map((o) => (
                <BaseSelect.Item key={o.value} value={o.value} className={`${MENU_ITEM} data-selected:text-ink`}>
                  <BaseSelect.ItemText className="min-w-0 flex-1 truncate">{o.label}</BaseSelect.ItemText>
                  <BaseSelect.ItemIndicator className="shrink-0 text-ink-2">
                    <Check width={14} height={14} weight="bold" />
                  </BaseSelect.ItemIndicator>
                </BaseSelect.Item>
              ))}
            </BaseSelect.List>
          </BaseSelect.Popup>
        </BaseSelect.Positioner>
      </BaseSelect.Portal>
    </BaseSelect.Root>
  );
}

/** One of two or three choices, side by side: one click, and every choice in view. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: readonly Option[];
  onChange: (v: T) => void;
  label: string;
}) {
  return (
    <ToggleGroup
      aria-label={label}
      value={[value]}
      onValueChange={(v) => {
        if (v[0]) onChange(v[0] as T);
      }}
      className="flex h-7 w-fit items-center gap-px rounded-control bg-field p-0.5 inset-ring inset-ring-line"
    >
      {options.map((o) => (
        <Toggle
          key={o.value}
          value={o.value}
          className="h-6 rounded-chip px-2.5 text-caption font-medium whitespace-nowrap text-ink-3 transition hover:text-ink data-pressed:bg-overlay data-pressed:text-ink data-pressed:shadow-raised"
        >
          {o.label}
        </Toggle>
      ))}
    </ToggleGroup>
  );
}

function Stepper(o: {
  label: string;
  value: number;
  onChange: (v: number) => void;
  min: number;
  max: number;
  step: number;
  unit: string;
}) {
  const btn = `flex size-6 items-center justify-center rounded-chip text-reading text-ink-2 transition-transform active:scale-97 hover:bg-hover hover:text-ink`;
  return (
    // biome-ignore lint/a11y/useSemanticElements: a fieldset draws its own border and legend
    <div
      role="group"
      aria-label={o.label}
      className="flex h-7 w-fit items-center rounded-control bg-field p-0.5 inset-ring inset-ring-line"
    >
      <button
        type="button"
        aria-label="Smaller"
        className={btn}
        disabled={o.value <= o.min}
        onClick={() => o.onChange(Math.max(o.min, o.value - o.step))}
      >
        −
      </button>
      <output className="w-[52px] text-center text-body font-medium text-ink tabular-nums">
        {o.value}
        <span className="text-ink-3"> {o.unit}</span>
      </output>
      <button
        type="button"
        aria-label="Larger"
        className={btn}
        disabled={o.value >= o.max}
        onClick={() => o.onChange(Math.min(o.max, o.value + o.step))}
      >
        +
      </button>
    </div>
  );
}

/**
 * A short text setting, saved when you leave the field or press Enter, or when Settings closes
 * with it still being typed (Esc, ⌘,): closing doesn't blur it.
 */
export function TextField(o: {
  label: string;
  value: string;
  placeholder: string;
  onSave: (v: string) => void;
  width?: string;
  mono?: boolean;
  disabled?: boolean;
}) {
  const [text, setText] = useState(o.value);
  // A new value from the server replaces what is typed.
  const [shown, setShown] = useState(o.value);
  if (o.value !== shown) {
    setShown(o.value);
    setText(o.value);
  }
  const latest = useRef({ text, value: o.value, onSave: o.onSave });
  useLayoutEffect(() => {
    latest.current = { text, value: o.value, onSave: o.onSave };
  });
  /** What was last sent, so a refusal's remount doesn't send it again. */
  const sent = useRef<string | null>(null);
  // One function for the field's whole life: it saves on blur, and once more as the field goes.
  const [save] = useState(() => () => {
    const { text, value, onSave } = latest.current;
    const typed = text.trim();
    if (typed === value || typed === sent.current) return;
    sent.current = typed;
    onSave(typed);
  });
  useEffect(() => save, [save]);
  return (
    <input
      value={text}
      disabled={o.disabled}
      onChange={(e) => {
        setText(e.target.value);
        sent.current = null;
      }}
      onBlur={save}
      onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
      placeholder={o.placeholder}
      spellCheck={false}
      autoComplete="off"
      aria-label={o.label}
      className={`${FIELD} ${o.width ?? "w-full"} ${o.mono ? "font-mono text-caption" : ""}`}
    />
  );
}

/**
 * A secret kept in your keychain and never shown again. A green dot says one is saved; Enter
 * saves what's typed, Remove deletes it.
 */
function ElsewhereNote({
  says,
  action,
  move,
  onMove,
}: {
  says: string;
  action: string;
  move: (value: string) => Promise<unknown>;
  onMove: (move: (value: string) => Promise<unknown>) => Promise<void>;
}) {
  return (
    <output className="flex min-h-7 items-center gap-2 rounded-control bg-accent-tint py-1 pr-1 pl-2.5 text-caption text-ink-2">
      <span className="min-w-0 flex-1 text-pretty">{says}</span>
      <Button tone="secondary" size="sm" onClick={() => onMove(move)}>
        {action}
      </Button>
    </output>
  );
}

export function SecretField({
  saved,
  store,
  label,
  placeholder,
  elsewhere,
}: {
  saved: boolean;
  /** Saves (or with null removes) the value; resolves to whether one is saved now. */
  store: (value: string | null) => Promise<boolean>;
  label: string;
  placeholder: string;
  /**
   * A value that belongs in another field says so, with a button
   * that saves it there. Nothing moves until it is pressed.
   */
  elsewhere?: (value: string) => { says: string; action: string; move: (value: string) => Promise<unknown> } | null;
}) {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const note = text.trim() ? (elsewhere?.(text) ?? null) : null;
  // Saved or removed shows in the field itself: its dot and its placeholder.
  const save = async (key: string | null) => {
    try {
      await store(key);
      setText("");
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Couldn't save the key.");
    }
  };
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="flex min-w-0 items-center gap-1.5">
        <div className="relative min-w-0 flex-1">
          <input
            type="password"
            value={text}
            onChange={(e) => {
              setText(e.target.value);
              setError(null);
            }}
            onKeyDown={(e) => e.key === "Enter" && text.trim() && void save(text.trim())}
            placeholder={saved ? "Saved" : placeholder}
            spellCheck={false}
            autoComplete="off"
            aria-label={saved ? `${label}, saved: type a new one to replace it` : label}
            aria-invalid={!!error}
            className={`${FIELD} w-full font-mono text-caption placeholder:font-sans placeholder:text-body ${saved ? "pl-6" : ""}`}
          />
          {saved && !text ? (
            <span aria-hidden className="absolute top-1/2 left-2.5 size-1.5 -translate-y-1/2 rounded-full bg-green" />
          ) : null}
        </div>
        {text.trim() ? (
          <Button tone="secondary" onClick={() => save(text.trim())}>
            Save
          </Button>
        ) : saved ? (
          <Button tone="ghost" onClick={() => save(null)}>
            Remove
          </Button>
        ) : null}
      </div>
      {note ? (
        <ElsewhereNote
          {...note}
          onMove={async (move) => {
            try {
              await move(text.trim());
              setText("");
              setError(null);
            } catch (e) {
              setError(e instanceof Error ? e.message : "Couldn't save the key.");
            }
          }}
        />
      ) : null}
      {error ? (
        <p role="alert" className="truncate text-caption text-red" title={error}>
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** Asks again. The arrow makes one turn per click: most checks answer too fast to show a wait. */
/** How long "Checked just now" stays after a check that changed nothing on screen. */
const CHECKED_MS = 4000;

/**
 * The arrow that asks again. A check that returns a promise is shown under way, then says beside
 * the arrow that it checked, or why it couldn't, until the next press.
 */
export function CheckAgain({ onCheck }: { onCheck: () => unknown }) {
  const [turns, setTurns] = useState(0);
  const [said, setSaid] = useState<{ error: string | null } | null>(null);
  useEffect(() => {
    if (!said || said.error) return;
    const gone = disposableTimeout(() => setSaid(null), CHECKED_MS);
    return () => gone.dispose();
  }, [said]);
  const check = () => {
    setTurns((n) => n + 1);
    setSaid(null);
    // Caught here: the button would drop a refusal unsaid.
    const asked = onCheck();
    if (!(asked instanceof Promise)) return;
    return asked.then(
      () => setSaid({ error: null }),
      (e) =>
        setSaid({
          error: isUnreachable(e) ? "nit isn't answering." : reasonOf(e) || "Couldn't check.",
        }),
    );
  };
  return (
    <>
      {said ? (
        <span
          role={said.error ? "alert" : "status"}
          title={said.error ?? undefined}
          className={`min-w-0 max-w-56 truncate text-caption ${said.error ? "text-red" : "text-ink-3"}`}
        >
          {said.error ?? "Checked just now"}
        </span>
      ) : null}
      <IconButton label="Check again" side="top" className="-mr-1.5" onClick={check}>
        <Refresh
          width={14}
          height={14}
          className="transition-transform duration-240 motion-reduce:transition-none"
          style={{ transform: `rotate(${turns * 360}deg)` }}
        />
      </IconButton>
    </>
  );
}

/** A state as an indicator: a dot and a few words, with a way to ask again. */
export function Status({ tone, text, onCheck }: { tone: string; text: string; onCheck?: () => unknown }) {
  return (
    <span className="flex min-w-0 items-center gap-2 text-body text-ink-2">
      <span aria-hidden className={`size-1.5 shrink-0 rounded-full ${tone}`} />
      <span className="truncate">{text}</span>
      {onCheck ? <CheckAgain onCheck={onCheck} /> : null}
    </span>
  );
}

export const Cmd = ({ children }: { children: string }) => (
  <code className="rounded-chip bg-inset px-1 py-px font-mono text-caption text-ink ring ring-line">{children}</code>
);
