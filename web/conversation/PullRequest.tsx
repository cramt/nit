import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { CoReviewLine } from "../ai/CoReviewLine";
import { HelpLink } from "../docs/HelpLink";
import { IClipboardService } from "../platform/clipboardService";
import { IGitHubService } from "../platform/gitHubService";
import { appScheme, changeLink, hostName, nitLink } from "../platform/hostLinks";
import { getState, setState, useStore } from "../platform/state";
import type { Check, CheckAnnotation, GitHubState, HostWeb } from "../platform/types";
import { useService } from "../platform/useService";
import { RatingCard } from "../review/RatingView";
import { OneAsk } from "../ui/Asks";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import {
  ArrowRight,
  CheckCircle,
  GitPullRequest,
  InfoCircle,
  Link,
  MinusCircle,
  OpenNewWindow,
  WarningTriangle,
  Xmark,
  XmarkCircle,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { SidePanel, SidePanelBody } from "../ui/SidePanel";
import { Spinner } from "../ui/Spinner";
import { Tooltip } from "../ui/Tooltip";
import { ago, Markdown } from "./Comments";
import { MessageLine, MessageSlot } from "./Message";
import { Decision, MyReviewLine, ReviewSubmit, ShowPending } from "./ReviewSubmit";
import { openSheet } from "./sheets";

type Ready = Extract<GitHubState, { status: "ready" }>;

const CHECK_ICON: Record<Check["state"], React.ReactNode> = {
  success: <CheckCircle width={14} height={14} className="text-green" />,
  failure: <XmarkCircle width={14} height={14} className="text-red" />,
  pending: <Spinner className="border-t-orange" />,
  neutral: <MinusCircle width={14} height={14} className="text-ink-3" />,
};

/** The one dot the header shows: red if anything failed, amber while anything runs, else green. */
function overall(checks: Check[]): Check["state"] | null {
  if (!checks.length) return null;
  if (checks.some((c) => c.state === "failure")) return "failure";
  if (checks.some((c) => c.state === "pending")) return "pending";
  return checks.some((c) => c.state === "success") ? "success" : "neutral";
}

const DOT: Record<Check["state"], string> = {
  failure: "bg-red",
  pending: "bg-orange",
  success: "bg-green",
  neutral: "bg-ink-3",
};

/** What the open pull request's dot says, in its tooltip. */
const CHECKS: Record<Check["state"], string> = {
  failure: "checks failed",
  pending: "checks running",
  success: "checks passed",
  neutral: "checks finished",
};

const PR_STATE = {
  OPEN: { label: "Open", tone: "bg-green-tint text-green-ink" },
  DRAFT: { label: "Draft", tone: "bg-selected text-ink-2" },
  MERGED: { label: "Merged", tone: "bg-accent-tint text-accent-ink" },
  CLOSED: { label: "Closed", tone: "bg-red-tint text-red-ink" },
} as const;

/**
 * The pull request this review is for, from the file list's header: a dot for its checks while it
 * is open, else whether it was merged, closed or is a draft; and the drawer with what the author
 * wrote and the checks.
 */
export function PullRequestButton() {
  const gh = useStore((s) => (s.github?.status === "ready" ? s.github : null));
  const open = useStore((s) => s.prOpen);
  const assumed = useStore((s) => (s.data?.baseAssumed ? s.data : null));
  const known = useStore((s) => s.data?.web?.pr ?? null);
  if (!gh) {
    if (assumed?.web?.pr) return <AssumedBase number={assumed.web.pr} base={assumed.base} />;
    return known ? <UnreadPullRequest number={known} /> : null;
  }
  const kind = gh.draft && gh.pr.state === "OPEN" ? "DRAFT" : (gh.pr.state as keyof typeof PR_STATE);
  const pr = PR_STATE[kind] ?? PR_STATE.OPEN;
  // An open pull request leads with its checks; any other says what it is, so a merged one
  // never passes for open.
  const live = kind === "OPEN";
  const state = live ? overall(gh.checks) : null;
  const failed = gh.checks.filter((c) => c.state === "failure").length;
  return (
    <Tooltip
      label={`Pull request #${gh.pr.number}${live ? "" : ` · ${pr.label}`}${state ? ` · ${CHECKS[state]}` : ""}`}
    >
      <button
        type="button"
        onClick={() => openSheet("pr")}
        aria-expanded={open}
        data-pr
        aria-label={`Pull request #${gh.pr.number}, ${pr.label.toLowerCase()}${live && failed ? `, ${failed} checks failed` : ""}`}
        className={`flex h-6 shrink-0 items-center gap-1.5 rounded-control px-1.5 text-caption tabular-nums transition-colors aria-expanded:bg-selected ${
          live ? "text-ink-2 hover:bg-hover hover:text-ink" : `font-medium ${pr.tone} hover:wash-hover`
        }`}
      >
        {state ? <span className={`size-1.5 rounded-full ${DOT[state]}`} /> : <GitPullRequest width={14} height={14} />}
        {/* Its number is in the tooltip and the drawer: the branch beside it keeps the room, and in a
            narrow file list the word goes too (the tooltip still says it). */}
        <span className="@max-[14rem]/head:hidden">{live ? `#${gh.pr.number}` : pr.label}</span>
      </button>
    </Tooltip>
  );
}

/**
 * A pull request opened by git alone: the host wasn't asked which branch it is against, so the
 * origin's default branch stands in. The dot says so, and the tooltip how to compare otherwise.
 */
function AssumedBase({ number, base }: { number: number; base: string }) {
  const label = `Compared against ${base}, the origin's default branch: nit didn't ask the host which branch #${number} is against. Change it from the file list, or sign in to GitHub.`;
  return <PanelButton number={number} label={label} />;
}

/** A pull request git found that nit can't read: the panel says why, and how to read it. */
function UnreadPullRequest({ number }: { number: number }) {
  const reason = useStore((s) => (s.github?.status === "unavailable" ? s.github.reason : null));
  return <PanelButton number={number} label={`Pull request #${number}${reason ? ` · ${reason}` : ""}`} />;
}

function PanelButton({ number, label }: { number: number; label: string }) {
  const open = useStore((s) => s.prOpen);
  return (
    <Tooltip label={label}>
      <button
        type="button"
        onClick={() => openSheet("pr")}
        aria-expanded={open}
        data-pr
        aria-label={label}
        className="flex h-6 shrink-0 items-center gap-1.5 rounded-control px-1.5 text-caption text-ink-2 tabular-nums transition-colors hover:bg-hover hover:text-ink aria-expanded:bg-selected"
      >
        <span className="size-1.5 rounded-full bg-orange" />
        <span>#{number}</span>
      </button>
    </Tooltip>
  );
}

/** The pull request, read like a document: who opened it, what it's for, and whether CI agrees. */
export function PullRequestSheet() {
  const open = useStore((s) => s.prOpen);
  const gh = useStore((s) => (s.github?.status === "ready" ? s.github : null));
  const branch = useStore((s) => s.data?.branch);
  const base = useStore((s) => s.data?.base);
  const web = useStore((s) => s.data?.web ?? null);
  const unread = !gh && web?.pr ? web : null;
  const close = () => setState({ prOpen: false });
  // Asked for while the panel couldn't show your review: it doesn't stand for a later opening.
  useEffect(() => {
    if (!open && getState().prAtReview) setState({ prAtReview: false });
  }, [open]);
  const state = gh
    ? PR_STATE[gh.draft && gh.pr.state === "OPEN" ? "DRAFT" : (gh.pr.state as keyof typeof PR_STATE)]
    : null;
  return (
    <SidePanel open={open && (!!gh || !!unread)} onOpenChange={(o) => setState({ prOpen: o })} width="w-[880px]">
      {unread ? <Unread web={unread} close={close} /> : null}
      {gh ? (
        <>
          <header className="shrink-0 px-8 pt-4 pb-5 shadow-hairline-b">
            <div className="flex h-7 items-center gap-2">
              <span className="text-caption text-ink-3 tabular-nums">Pull request #{gh.pr.number}</span>
              <span className="ml-auto flex items-center gap-1">
                <a
                  href={gh.pr.url}
                  target="_blank"
                  rel="noreferrer"
                  className="flex h-7 items-center gap-1.5 rounded-control px-2 text-body text-ink-2 transition-colors hover:bg-hover hover:text-ink"
                >
                  Open on GitHub <OpenNewWindow width={12} height={12} />
                </a>
                <CopyNitLink url={gh.pr.url} />
                <HelpLink page="pull-request" label="Docs: the pull request" />
                <Kbd k="Esc" quiet />
                <IconButton label="Close" keys="Esc" onClick={close}>
                  <Xmark />
                </IconButton>
              </span>
            </div>
            <SidePanel.Title className="mt-2 text-display font-semibold text-balance text-ink">
              {gh.pr.title}
            </SidePanel.Title>
            <SidePanel.Description className="mt-2.5 flex flex-wrap items-center gap-x-2.5 gap-y-1.5 text-caption text-ink-3">
              {state ? (
                <span className={`flex h-5 items-center gap-1 rounded-chip px-1.5 font-medium ${state.tone}`}>
                  <GitPullRequest width={12} height={12} />
                  {state.label}
                </span>
              ) : null}
              {gh.author ? (
                <span className="flex items-center gap-1.5">
                  {gh.author.avatar ? <img src={gh.author.avatar} alt="" className="size-4 rounded-full" /> : null}
                  <span className="font-medium text-ink-2">{gh.author.login}</span>
                  <span>opened {ago(gh.openedAt)}</span>
                </span>
              ) : (
                <span>Opened {ago(gh.openedAt)}</span>
              )}
              <Branches head={branch} base={(gh.pr.base ?? base)?.replace(/^origin\//, "")} />
            </SidePanel.Description>
          </header>
          <SidePanelBody className="space-y-5 px-8 pt-5 pb-10">
            {/* Read first, then judge: the description leads; the checks, the effort and your
                review follow, as on GitHub. */}
            {gh.body.trim() ? (
              <section aria-label="Description" className="doc [--doc-gutter:2rem]">
                <Markdown source={gh.body} />
              </section>
            ) : (
              <p className="text-body text-ink-3">No description.</p>
            )}
            <div className="mt-8! space-y-4 pt-7 shadow-hairline-t">
              {gh.checks.length ? <Checks checks={gh.checks} annotations={gh.annotations} /> : null}
              <RatingCard />
              <CoReviewLine />
              <YourReview gh={gh} />
            </div>
          </SidePanelBody>
        </>
      ) : null}
    </SidePanel>
  );
}

/**
 * The branch and the one it merges into, as one quiet line: `fix/pages → main`. A long branch
 * name gives way first; its tooltip has it whole.
 */
function Branches({ head, base }: { head?: string; base?: string }) {
  if (!head || !base) return null;
  return (
    <span className="flex min-w-0 items-center gap-1 font-mono text-ink-2" title={`${head} into ${base}`}>
      <span className="min-w-0 truncate">{head}</span>
      <ArrowRight width={12} height={12} className="shrink-0 text-ink-3" aria-label="into" />
      <span className="shrink-0">{base}</span>
    </span>
  );
}

/** Your review, from the panel: where it stands, and the box that submits it. */
function YourReview({ gh }: { gh: Ready }) {
  const settled = gh.pr.state === "MERGED" || gh.pr.state === "CLOSED";
  const box = useRef<HTMLElement>(null);
  const atReview = useStore((s) => s.prAtReview);
  // Before the panel's own first focus, which then leaves a focus already inside it.
  useLayoutEffect(() => {
    if (!atReview || !box.current) return;
    setState({ prAtReview: false });
    box.current.querySelector<HTMLElement>("[data-pressed]")?.focus({ preventScroll: true });
    box.current.scrollIntoView({ block: "nearest" });
  }, [atReview]);
  return (
    <section ref={box} aria-label="Your review" className="rounded-card bg-inset px-3.5 pt-2.5 pb-3 ring ring-line">
      <div className="mb-1 flex h-6 items-center justify-between gap-2">
        <h3 className="text-caption font-medium text-ink-3">Your review</h3>
        <Decision gh={gh} />
      </div>
      <MyReviewLine gh={gh} />
      {settled ? (
        <p className="mt-1 text-caption text-ink-3">
          {gh.pr.state === "MERGED" ? "Merged" : "Closed"}: a review still posts.
        </p>
      ) : null}
      <div className="mt-3">
        <ReviewSubmit gh={gh} pending={<ShowPending />} />
      </div>
    </section>
  );
}

/** A pull request nit found by git alone: what it can't do yet, and the way to it. */
function Unread({ web, close }: { web: HostWeb; close: () => void }) {
  const gitHub = useService(IGitHubService);
  // When Try again last asked, and whether nit could: the same answer again reads as a fresh one.
  const [checked, setChecked] = useState<{ at: number; asked: boolean } | null>(null);
  const tryAgain = async () => {
    const asked = await gitHub.checkPullRequest();
    setChecked({ at: Date.now(), asked });
  };
  const reason = useStore((s) => (s.github?.status === "unavailable" ? s.github.reason : null));
  // A sign-in only where one is missing; where GitHub just didn't answer, asking again is the way on.
  const signedOut = useStore((s) => s.github?.status === "unavailable" && !!s.github.signedOut);
  const link = changeLink(web);
  return (
    <>
      <header className="shrink-0 px-6 pt-4 pb-4 shadow-hairline-b">
        <div className="flex h-7 items-center gap-2">
          <span className="text-body text-ink-3 tabular-nums">#{web.pr}</span>
          <span className="ml-auto flex items-center gap-1">
            {link ? (
              <a
                href={link}
                target="_blank"
                rel="noreferrer"
                className="flex h-7 items-center gap-1.5 rounded-control px-2 text-body text-ink-2 transition-colors hover:bg-hover hover:text-ink"
              >
                Open on {hostName(web)} <OpenNewWindow width={12} height={12} />
              </a>
            ) : null}
            <HelpLink page="pull-request" label="Docs: the pull request" />
            <Kbd k="Esc" quiet />
            <IconButton label="Close" keys="Esc" onClick={close}>
              <Xmark />
            </IconButton>
          </span>
        </div>
        <SidePanel.Title className="mt-2 text-display font-semibold text-ink">Pull request #{web.pr}</SidePanel.Title>
      </header>
      <div className="space-y-3 px-6 py-5">
        {signedOut ? (
          <OneAsk
            title="Sign in to GitHub to see this pull request"
            action={
              <Button
                tone="primary"
                size="sm"
                onClick={() => setState({ prOpen: false, settingsOpen: true, settingsSection: "github" })}
              >
                Sign in to GitHub
              </Button>
            }
            onLater={close}
          >
            {reason}
          </OneAsk>
        ) : (
          <p className="text-body text-ink-2">{reason ?? "nit is reaching the pull request…"}</p>
        )}
        {signedOut ? null : web.kind === "github" && reason ? (
          <Button tone="primary" onClick={tryAgain}>
            Try again
          </Button>
        ) : null}
        {checked ? (
          <output className={`block text-caption ${checked.asked ? "text-ink-3" : "text-red"}`}>
            {checked.asked ? "Still unavailable" : "Couldn't check. Try again in a moment."} · {clock(checked.at)}
          </output>
        ) : null}
        <p className="text-caption text-ink-3">
          {web.kind === "github"
            ? "Until then there's no review to submit here: your comments stay pending. "
            : `nit doesn't post to ${hostName(web)}. `}
          <Kbd k="Mod+Shift+Enter" quiet /> copies them as Markdown.
        </p>
      </div>
    </>
  );
}

/** A time of day to the second: a check made twice in a minute reads as two. */
const clock = (ms: number) =>
  new Date(ms).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit", second: "2-digit" });

function Checks({ checks, annotations }: { checks: Check[]; annotations: CheckAnnotation[] }) {
  const done = checks.filter((c) => c.state === "success").length;
  const flagged = (name: string) => annotations.filter((a) => a.check === name && a.level !== "notice").length;
  // What needs you (failed, still running) is listed; passed and skipped fold into one row.
  const [all, setAll] = useState(false);
  const quiet = checks.filter((c) => c.state === "success" || c.state === "neutral").length;
  const shown = all ? checks : checks.filter((c) => c.state === "failure" || c.state === "pending");
  return (
    <section className="overflow-hidden rounded-card bg-inset py-1.5 ring ring-line">
      <div className="px-3.5 pt-1 pb-1 text-caption font-medium text-ink-3 tabular-nums">
        Checks · {done} of {checks.length} passed
      </div>
      <ul>
        {shown.map((c, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: matrix jobs can share a name
          <li key={i}>
            <a
              href={c.url ?? undefined}
              target="_blank"
              rel="noreferrer"
              className="flex h-7 items-center gap-2 px-3.5 text-body hover:bg-hover"
            >
              <span className="flex size-4 shrink-0 items-center justify-center">{CHECK_ICON[c.state]}</span>
              <span className="shrink-0 truncate text-ink-2">{c.name}</span>
              {c.summary ? <span className="min-w-0 truncate text-ink-3">{c.summary}</span> : null}
              {flagged(c.name) ? (
                <span className="ml-auto shrink-0 text-caption text-orange tabular-nums">
                  {flagged(c.name)} {flagged(c.name) === 1 ? "line" : "lines"}
                </span>
              ) : null}
            </a>
          </li>
        ))}
      </ul>
      {quiet && !all ? (
        <button
          type="button"
          onClick={() => setAll(true)}
          className="flex h-7 w-full items-center gap-2 px-3.5 text-body text-ink-3 tabular-nums hover:bg-hover hover:text-ink-2"
        >
          <span className="flex size-4 shrink-0 items-center justify-center">{CHECK_ICON.success}</span>
          {done} passed{quiet > done ? `, ${quiet - done} skipped` : ""}
          <span className="ml-auto text-caption">Show</span>
        </button>
      ) : null}
    </section>
  );
}

const LEVEL = {
  failure: { icon: <XmarkCircle width={14} height={14} />, ink: "text-red", tint: "bg-red-tint" },
  warning: { icon: <WarningTriangle width={14} height={14} />, ink: "text-orange", tint: "bg-orange-tint" },
  notice: { icon: <InfoCircle width={14} height={14} />, ink: "text-ink-3", tint: "bg-inset" },
} as const;

/** What a CI check said about these lines, under them. */
export function CheckAnnotationRow({ id }: { id: string }) {
  const a = useStore((s) => (s.github?.status === "ready" ? s.github.annotations.find((x) => x.id === id) : null));
  if (!a) return null;
  const l = LEVEL[a.level];
  return (
    <MessageSlot>
      <CheckLine check={a.check} title={a.title} message={a.message} mark={<span className={l.ink}>{l.icon}</span>} />
    </MessageSlot>
  );
}

/** What a check said about a line, as one line: its name and first words, and all of it on a click. */
function CheckLine({
  check,
  title,
  message,
  mark,
}: {
  check: string;
  title: string | null;
  message: string;
  mark: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <MessageLine
      mark={mark}
      label={check}
      text={[title, message.trim().split("\n")[0]].filter(Boolean).join(" · ")}
      open={open}
      onToggle={() => setOpen((o) => !o)}
    >
      {title ? <p className="font-medium text-ink">{title}</p> : null}
      <p className="whitespace-pre-wrap">{message}</p>
    </MessageLine>
  );
}

/** Copies nit's link to the pull request (`nit://github.com/acme/shop/pull/7`): it opens the review on whoever's nit opens it. */
function CopyNitLink({ url }: { url: string }) {
  const clipboard = useService(IClipboardService);
  const scheme = appScheme();
  const link = scheme ? nitLink(url, scheme) : null;
  if (!link) return null;
  return (
    <IconButton label="Copy nit link" onClick={() => clipboard.copy(link, "nit link")}>
      <Link />
    </IconButton>
  );
}
