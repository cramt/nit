import { CatchBoundary } from "@tanstack/react-router";
import { lazy, Suspense, useEffect } from "react";
import { AgentPanel } from "../ai/AgentPanel";
import { SignInDialog } from "../ai/SignIn";
import { disposableInterval } from "../base/async";
import { Shortcuts } from "../commands/keyboard";
import { Palette } from "../commands/Palette";
import { ShortcutsSheet } from "../commands/ShortcutsSheet";
import { PullRequestSheet } from "../conversation/PullRequest";
import { ReviewSheet } from "../conversation/ReviewSheet";
import { IConnectionService } from "../platform/connectionService";
import { IDraftsService } from "../platform/draftsService";
import { reasonOf } from "../platform/errors";
import { IGitHubService } from "../platform/gitHubService";
import { isFilesPanelShown, isOutlinePanelShown } from "../platform/layoutService";
import { ILicenseService } from "../platform/licenseService";
import { ILiveService } from "../platform/liveService";
import { INavigationService } from "../platform/navigationService";
import { currentFileOf, IReviewService } from "../platform/reviewService";
import { getState, useStore } from "../platform/state";
import { IUpdateService } from "../platform/updateService";
import { useService } from "../platform/useService";
import { ChangesPane } from "../review/ChangesPane";
import { DiffPane } from "../review/DiffPane";
import { FilePane } from "../review/FilePane";
import { FocusRail } from "../review/Focus";
import { FileList } from "../review/files/FileList";
import { HoverCard } from "../review/HoverCard";
import { OutlinePanel } from "../review/outline/Outline";
import { CodeProviders } from "../review/pool";
import { useFindMarks } from "../search/marks";
import { SettingsDialog } from "../settings/SettingsEntry";
import { AllReviews, EmptyState, Reload } from "../ui/EmptyState";
import { WarningCircle } from "../ui/icons";
import { basename } from "../ui/paths";
import { EmptyReview } from "./EmptyReview";
import { Loading } from "./Loading";
import { Overlay } from "./Overlay";
import { tabTitle } from "./title";

/** How often the pull request is asked about while the tab is visible. */
const GITHUB_POLL_MS = 60_000;

/** What stands in for the code when drawing it broke. */
function BrokenPane({ error }: { error: unknown }) {
  const name = useStore((s) => currentFileOf(s)?.name);
  return (
    <div className="min-w-0 flex-1">
      <EmptyState
        icon={<WarningCircle />}
        title={name ? `nit couldn't show ${basename(name)}` : "nit couldn't show this"}
        body={`The rest of the review still works. (${reasonOf(error)})`}
        actions={<Reload />}
      />
    </div>
  );
}

// Each shows only in its own view (a merge's conflicts, a search of the repository), so its code
// loads when it first opens, not with every review.
const ConflictsPane = lazy(() =>
  import("../review/conflicts/ConflictsPane").then((m) => ({ default: m.ConflictsPane })),
);
const SearchPane = lazy(() => import("../search/Search").then((m) => ({ default: m.SearchPane })));

/** A review: the file tree, the code, the outline, and every sheet and dialog over them. */
export function App() {
  return (
    <CodeProviders>
      <Review />
    </CodeProviders>
  );
}

function Review() {
  const draftsService = useService(IDraftsService);
  const navigation = useService(INavigationService);
  const review = useService(IReviewService);
  const live = useService(ILiveService);
  const gitHub = useService(IGitHubService);
  const license = useService(ILicenseService);
  const updates = useService(IUpdateService);
  const nitConnection = useService(IConnectionService);
  const hasData = useStore((s) => s.data !== null);
  const error = useStore((s) => s.error);
  const count = useStore((s) => s.files.length);
  const narrow = useStore((s) => s.narrow);
  const files = useStore(isFilesPanelShown);
  const outline = useStore((s) => isOutlinePanelShown(s) && !s.searchOpen);
  const browsing = useStore((s) => s.browse !== null);
  const view = useStore((s) => s.view);
  const searching = useStore((s) => s.searchOpen);
  const focus = useStore((s) => s.focusMode);
  // What the pane draws: another file, or the same one read again, is tried afresh.
  const pane = useStore((s) => `${s.rev}:${currentFileOf(s)?.name}:${s.view}:${s.browse?.path}:${s.searchOpen}`);
  useFindMarks();
  const title = useStore((s) => tabTitle(s.data, s.github?.status === "ready" ? s.github.pr : null));
  useEffect(() => {
    document.title = title;
  }, [title]);

  useEffect(() => {
    // The URL says where you were: a reload or a shared link opens there.
    review
      .loadReview()
      .then(() => navigation.applyUrl())
      .then(() => draftsService.restoreBackups());
    void license.loadLicense();
    void gitHub.loadPullRequest();
    // An update under way, or one just done: the server's to say, on every load.
    void updates.loadStatus();
    const connection = live.connect();
    // Threads refresh every minute while the tab is visible (and when you come back to it).
    const poll = disposableInterval(
      () => document.visibilityState === "visible" && void gitHub.loadPullRequest(),
      GITHUB_POLL_MS,
    );
    // Coming back to the tab, or nit to the page, picks up edits made in the editor or by an agent.
    const onVisible = () => {
      if (document.visibilityState !== "visible") return;
      // Not while a suggestion is typed into the diff: a reload would swap the file under the editor.
      if (getState().editing === null && !getState().suggesting) void review.loadReview({ quiet: true });
      void gitHub.loadPullRequest();
    };
    document.addEventListener("visibilitychange", onVisible);
    const returned = nitConnection.onDidReturn(onVisible);
    return () => {
      poll.dispose();
      returned.dispose();
      document.removeEventListener("visibilitychange", onVisible);
      connection.dispose();
    };
  }, [
    // The URL says where you were: a reload or a shared link opens there.
    review.loadReview,
    gitHub.loadPullRequest,
    license.loadLicense,
    navigation.applyUrl,
    draftsService.restoreBackups,
    live.connect,
    nitConnection,
    updates,
  ]);

  if (error && !hasData)
    return (
      <div className="contents" data-unreachable>
        <EmptyState
          icon={<WarningCircle />}
          title="Couldn't load the review"
          body="Run nit in a terminal if it stopped: this tab loads again by itself."
          actions={
            <>
              <Reload />
              <AllReviews />
            </>
          }
        />
      </div>
    );
  if (!hasData) return <Loading />;
  // A merge stopped on conflicts takes the whole page: its own file list, no outline.
  if (view === "conflicts")
    return (
      <div className="flex h-full">
        <Suspense fallback={null}>
          <ConflictsPane />
        </Suspense>
        <Shortcuts />
        <Palette />
        <SettingsDialog />
        <ShortcutsSheet />
      </div>
    );
  // Nothing changed: the palette, Settings and the shortcuts still open, as on every screen.
  if (!count)
    return (
      <>
        <EmptyReview />
        <Shortcuts />
        <Palette />
        <SettingsDialog />
        <ShortcutsSheet />
      </>
    );

  return (
    <div className="flex h-full">
      {focus ? <FocusRail /> : null}
      {files && !narrow ? <FileList /> : null}
      {/* A file that can't be drawn leaves the rest of the review: another file, your comments. */}
      <CatchBoundary getResetKey={() => pane} errorComponent={BrokenPane}>
        {searching ? (
          <Suspense fallback={null}>
            <SearchPane />
          </Suspense>
        ) : browsing ? (
          <FilePane />
        ) : view === "agent" ? (
          <ChangesPane />
        ) : (
          <DiffPane />
        )}
      </CatchBoundary>
      {outline && !narrow ? <OutlinePanel /> : null}
      {files && narrow ? (
        <Overlay side="left">
          <FileList />
        </Overlay>
      ) : null}
      {outline && narrow ? (
        <Overlay side="right">
          <OutlinePanel />
        </Overlay>
      ) : null}
      <Shortcuts />
      <Palette />
      <HoverCard />
      <AgentPanel />
      <PullRequestSheet />
      <ReviewSheet />
      <SignInDialog />
      <SettingsDialog />
      <ShortcutsSheet />
    </div>
  );
}
