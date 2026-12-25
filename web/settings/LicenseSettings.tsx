import { use, useState } from "react";
import { api, type LicenseStatus } from "../platform/api";
import { ILicenseService } from "../platform/licenseService";
import { INotificationService } from "../platform/notificationService";
import { setState, useStore } from "../platform/state";
import { useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { ArrowUpRight, Check, Sparks } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { Skeleton } from "../ui/Spinner";
import { Tooltip } from "../ui/Tooltip";
import { Card, CheckAgain, Find, Row, Section } from "./SettingsControls";

/** A small drawing of a feature at work, in the page's own colours: a sample, not the review's data. */
const SHOT = "h-24 overflow-hidden rounded-control bg-page p-3 inset-ring inset-ring-line";

/**
 * What nit Pro adds, each drawn at work with its key where it has one: the page shows what a key
 * is for before it asks for one.
 */
const FEATURES = [
  {
    name: "Co-review",
    text: "A second reader goes through the whole diff and proposes comments. Nothing is posted until you accept it.",
    shot: (
      <div className="flex flex-col gap-1.5">
        <span className="flex items-center gap-1.5 font-mono text-micro text-ink-3">
          <Sparks width={12} height={12} className="text-accent-ink" />
          sum.ts:4
        </span>
        <span className="truncate text-caption text-ink">A negative total rounds toward zero here.</span>
        <span className="flex items-center gap-1.5">
          <Chip tone="accent">Accept</Chip>
          <Kbd k="y" />
        </span>
      </div>
    ),
  },
  {
    name: "Ask about any lines",
    keys: "Mod+i",
    text: "The answer comes in under the lines you chose, read from the code around them and the project's guidelines.",
    shot: (
      <div className="flex flex-col gap-1.5">
        <span className="truncate font-mono text-micro text-ink-2">return round ? Math.round(t) : t;</span>
        <span className="flex flex-col rounded-control bg-surface px-2 py-1.5 inset-ring inset-ring-line">
          <span className="truncate text-micro text-ink-3">What could go wrong here?</span>
          <span className="truncate text-caption text-ink">Callers passing cents get whole units.</span>
        </span>
      </div>
    ),
  },
  {
    name: "Reading order",
    text: "The files in the order that makes the change easiest to follow, each with why it comes next.",
    shot: (
      <ol className="flex flex-col gap-1.5 text-micro">
        {[
          ["sum.ts", "the change itself"],
          ["total.ts", "its only caller"],
          ["sum.test.ts", "what it promises now"],
        ].map(([file, why], n) => (
          <li key={file} className="flex min-w-0 items-baseline gap-2">
            <span className="w-2 shrink-0 text-ink-3 tabular-nums">{n + 1}</span>
            <span className="shrink-0 font-mono text-ink">{file}</span>
            <span className="truncate text-ink-3">{why}</span>
          </li>
        ))}
      </ol>
    ),
  },
  {
    name: "Apply with AI",
    keys: "Mod+Shift+a",
    text: "Hand your comments to AI, then review what it changed.",
    shot: (
      <div className="flex flex-col gap-1.5">
        <span className="flex flex-col overflow-hidden rounded-chip font-mono text-micro">
          <span className="truncate bg-red-tint px-1.5 py-px text-red-ink">− return t;</span>
          <span className="truncate bg-green-tint px-1.5 py-px text-green-ink">
            + return round ? Math.round(t) : t;
          </span>
        </span>
        <span className="flex items-center gap-1.5 text-micro text-ink-3">
          <Check width={12} height={12} weight="bold" className="text-green" />2 comments applied
        </span>
      </div>
    ),
  },
];

/**
 * The four features as one ruled grid, two by two; one column in a phone's width. The rules are
 * the gaps: the list is the colour of a hairline and each cell covers it. Not drawn while searching.
 */
export function Features() {
  if (use(Find)) return null;
  return (
    <ul className="grid grid-cols-2 gap-px overflow-hidden rounded-card bg-line shadow-raised @max-[520px]/settings:grid-cols-1">
      {FEATURES.map((f) => (
        <li key={f.name} className="flex flex-col bg-surface p-4">
          <div aria-hidden className={SHOT}>
            {f.shot}
          </div>
          <span className="mt-3 flex items-center gap-2">
            <span className="min-w-0 flex-1 truncate text-body font-semibold text-ink">{f.name}</span>
            {f.keys ? <Kbd k={f.keys} bound /> : null}
          </span>
          <span className="mt-0.5 text-caption text-pretty text-ink-2">{f.text}</span>
        </li>
      ))}
    </ul>
  );
}

/** The edition as an indicator: a dot, one word, and only the detail words can't carry. */
function edition(l: LicenseStatus): { dot: string; word: string; detail: string; tip: string } {
  const e = l.edition;
  const day = (ms: number) =>
    new Date(ms).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
  if (e.edition === "community" && e.locked === "updates-ended")
    return {
      dot: "bg-orange",
      word: "Community",
      detail: "updates ended",
      tip: `Your subscription ended on ${day(e.endedAt)}, before this version came out. Renew it to use AI features here; the versions from before keep them.`,
    };
  if (e.edition === "community") {
    const why = {
      "no-key": [
        "no key",
        "AI features need a licence key. The free trial gives you one: start it, then paste the key here.",
      ],
      "key-invalid": [
        "key inactive",
        "Dodo Payments says the key is no longer valid: a subscription that ended or is on hold, or a refund.",
      ],
      offline: ["offline", "The key couldn't be checked for 14 days. AI features return once it can."],
      unchecked: ["checking", "nit checks the key with Dodo Payments as soon as it can."],
      "clock-back": [
        "clock went back",
        "This computer's clock went back since nit last checked your key. Set the clock right, or check again online.",
      ],
    }[e.locked];
    return { dot: "bg-orange", word: "Community", detail: why[0], tip: why[1] };
  }
  if (e.reason === "local")
    return {
      dot: "bg-green",
      word: "Pro",
      detail: "your own build",
      tip: "A nit you built yourself asks for no licence key. A published release does.",
    };
  if (e.reason === "key") {
    const plans: Record<string, string> = { year: "yearly", lifetime: "lifetime", shared: "shared key" };
    const plan = plans[e.plan] ?? "key";
    return { dot: "bg-green", word: "Pro", detail: plan, tip: `${e.product}, checked with Dodo Payments` };
  }
  return {
    dot: "bg-green",
    word: "Pro",
    detail: `updates ended ${day(e.endedAt)}`,
    tip: "Your subscription ended, and this version is yours to keep: it came out before it did. Later versions need the subscription again.",
  };
}

/** The way to a key, at the head of the page: the free trial without one, renewing with one that stopped working. */
export function TrialLink() {
  const l = useStore((s) => s.license);
  // Pro already, by a key or as a build of your own: nothing to start or renew.
  if (!l || l.edition.edition !== "community") return null;
  return (
    <a
      href={l.buy}
      target="_blank"
      rel="noreferrer"
      className="flex h-7 shrink-0 items-center gap-1 rounded-control bg-accent-solid px-2.5 text-body font-medium text-on-accent shadow-solid transition hover:bg-accent-solid-hover active:scale-97"
    >
      {l.key ? "Renew" : "Start free trial"}
      <ArrowUpRight width={12} height={12} className="text-on-accent-2" />
    </a>
  );
}

/**
 * nit Pro: the edition, the key (activate or deactivate this device) and Dodo's errors. Drawn
 * with the rows and card of Settings, where it is a page.
 */
export function LicenseSettings() {
  const license = useService(ILicenseService);
  const notifications = useService(INotificationService);
  const l = useStore((s) => s.license);
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const act = async (work: () => Promise<LicenseStatus>, done: string) => {
    setBusy(true);
    setError(null);
    await work()
      .then((license) => {
        setState({ license });
        setKey("");
        notifications.info(done);
      })
      .catch((e) => setError(e instanceof Error ? e.message : "Dodo Payments couldn't be reached."))
      .finally(() => setBusy(false));
  };
  const e = l ? edition(l) : null;
  const activate = () => void act(() => api.activateLicense(key.trim()), "nit Pro is on");
  return (
    <Section>
      <Card>
        <Row label="Edition" find="nit pro licence license trial community buy">
          {e ? (
            <Tooltip label={e.tip} side="top">
              <span className="flex min-w-0 items-center gap-2 text-body">
                <span aria-hidden className={`size-1.5 shrink-0 rounded-full ${e.dot}`} />
                <span className="font-medium text-ink">{e.word}</span>
                <span className="truncate text-ink-2">{e.detail}</span>
              </span>
            </Tooltip>
          ) : (
            <output aria-label="Loading…">
              <Skeleton className="w-24" />
            </output>
          )}
          <CheckAgain onCheck={() => license.loadLicense(true)} />
        </Row>
        {l ? (
          <Row
            label="Licence key"
            doc={`A key works on a few of your devices. nit checks it once a day, sending only the key and “${l.device}”.`}
            find="nit pro license activate deactivate device"
            hint={error ? <span className="text-red">{error}</span> : undefined}
            wide={!l.key}
          >
            {l.key ? (
              <>
                <Tooltip label={`${l.key.product} on ${l.device}`} side="top">
                  <span className="min-w-0 truncate font-mono text-caption text-ink-2">•••• {l.key.last4}</span>
                </Tooltip>
                <Button
                  tone="ghost"
                  className="-mr-1.5"
                  loading={busy}
                  onClick={() => act(api.deactivateLicense, "This device no longer uses your key")}
                >
                  Deactivate
                </Button>
              </>
            ) : (
              <div className="flex min-w-0 items-center gap-1.5">
                <input
                  type="password"
                  value={key}
                  onChange={(ev) => {
                    setKey(ev.target.value);
                    setError(null);
                  }}
                  onKeyDown={(ev) => ev.key === "Enter" && key.trim() && !busy && activate()}
                  placeholder="Paste your key"
                  spellCheck={false}
                  autoComplete="off"
                  aria-label="Licence key"
                  aria-invalid={!!error}
                  className="h-7 min-w-0 flex-1 rounded-control bg-field px-2.5 font-mono text-caption text-ink inset-ring inset-ring-line outline-none transition placeholder:font-sans placeholder:text-body placeholder:text-ink-3 focus:shadow-focus-field"
                />
                <Button tone="secondary" loading={busy} disabled={!key.trim()} onClick={activate}>
                  Activate
                </Button>
              </div>
            )}
          </Row>
        ) : null}
      </Card>
    </Section>
  );
}
