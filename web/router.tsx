import { createRootRoute, createRoute, createRouter, lazyRouteComponent, Outlet } from "@tanstack/react-router";
import { isUnreachable, reasonOf } from "./platform/errors";
import {
  claudeAuthQuery,
  codexAuthQuery,
  commandsQuery,
  githubAccountQuery,
  launchpadQuery,
  queryClient,
  waitingQuery,
} from "./platform/query";
import { picked, repositories } from "./settings/repositories";
import { AllReviews, EmptyState, Reload } from "./ui/EmptyState";
import { Search, WarningCircle } from "./ui/icons";

/**
 * nit's pages, each loaded when it's opened. Moving between the Launchpad and Settings stays in
 * the page; a review is a page of its own (`/r/<id>/`): its address sets where its API is and its
 * navigation keeps its own history (`navigationService.ts`), so a link to it loads the document.
 */
const root = createRootRoute({ component: Outlet });

const launchpad = createRoute({
  getParentRoute: () => root,
  path: "/",
  loader: () => {
    // GitHub is slow: its pull requests come in after the page shows the reviews.
    void queryClient.prefetchQuery(waitingQuery);
    return queryClient.ensureQueryData(launchpadQuery);
  },
  component: lazyRouteComponent(() => import("./launchpad/Launchpad"), "Launchpad"),
});

/**
 * Settings: nit's own, so it opens with no review. What one repository decides is shown for the
 * one in `?repo=` (a review's id), else the latest reviewed (`settings/repositories.ts`). Its
 * page is `?page=`, so each one is an entry in history.
 */
export const settings = createRoute({
  getParentRoute: () => root,
  path: "/settings",
  validateSearch: (search: Record<string, unknown>): { repo?: string; page?: string } => ({
    ...(typeof search.repo === "string" ? { repo: search.repo } : {}),
    ...(typeof search.page === "string" ? { page: search.page } : {}),
  }),
  loaderDeps: ({ search }) => ({ repo: search.repo }),
  loader: async ({ deps }) => {
    const { reviews } = await queryClient.ensureQueryData(launchpadQuery);
    const repos = repositories(reviews);
    const repo = picked(reviews, repos, deps.repo);
    // Every page's answers before Settings shows, so none arrives late.
    await Promise.allSettled(
      [commandsQuery(repo), githubAccountQuery(repo), claudeAuthQuery, codexAuthQuery].map((q) =>
        queryClient.ensureQueryData(q as Parameters<typeof queryClient.ensureQueryData>[0]),
      ),
    );
    return { repos, repo };
  },
  component: lazyRouteComponent(() => import("./settings/SettingsPage"), "SettingsPage"),
});

/** A link to a pull request (`nit://github.com/acme/shop/pull/7`): opens its review. */
const pull = createRoute({
  getParentRoute: () => root,
  path: "/$host/$owner/$repo/pull/$number",
  component: lazyRouteComponent(() => import("./launchpad/OpenPull"), "OpenPull"),
});

const review = createRoute({
  getParentRoute: () => root,
  path: "/r/$id",
  component: lazyRouteComponent(() => import("./app/App"), "App"),
});

export const router = createRouter({
  routeTree: root.addChildren([launchpad, settings, pull, review]),
  trailingSlash: "preserve",
  defaultNotFoundComponent: () => (
    <EmptyState
      icon={<Search />}
      title="Nothing here"
      body="nit has no page at this address."
      actions={<AllReviews tone="primary" />}
    />
  ),
  // A page whose code didn't load (nit stopped, or restarting), or one that broke: two things to do about.
  defaultErrorComponent: ({ error }) => (
    // A tab that couldn't reach nit loads again by itself once nit is back (main.tsx).
    <div className="contents" data-unreachable={isUnreachable(error) || undefined}>
      <EmptyState
        icon={<WarningCircle />}
        {...(isUnreachable(error)
          ? { title: "nit didn't answer", body: "Run nit in a terminal if it stopped: this tab loads again by itself." }
          : { title: "Something broke on this page", body: `Your comments are saved. (${reasonOf(error)})` })}
        actions={
          <>
            <Reload />
            <AllReviews />
          </>
        }
      />
    </div>
  ),
});

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
