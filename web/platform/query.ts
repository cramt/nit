import { experimental_createQueryPersister } from "@tanstack/query-persist-client-core";
import { QueryClient, queryOptions, useQuery } from "@tanstack/react-query";
import { useEffect, useMemo } from "react";
import { runWhenIdle } from "../base/async";
import { type At, api } from "./api";
import { idbStorage } from "./idb";
import { type State, useStore } from "./state";
import type { Draft, ImpactSymbol, Symbol as Sym } from "./types";

/**
 * Server data the page reads, cached by TanStack Query; what a page needs before it draws is
 * loaded by its route (`router.tsx`) into this same cache. Three kinds:
 * - fixed by its key (`FIXED`): a file's text or a hover at one version of the review, whose key
 *   holds that version (`rev`, a hash of the diff). Never stale: a reload that changes the diff
 *   asks under a new key, an unchanged one keeps everything, nothing is cleared by hand.
 * - live (`LIVE`): a sign-in, a saved key, the reviews nit remembers. Asked again whenever a
 *   screen shows it.
 * - everything else: fresh for half a minute, then asked again when you come back to the window.
 * Entries nobody is using are dropped after a few minutes, so big files don't pile up.
 */
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 30_000,
      retry: 1, // nit's server is local: a second failure won't be a fluke
      refetchOnWindowFocus: true, // what's stale is asked again when you come back to the window
    },
  },
});

/** For an answer its key fixes (a version of the review, a file's text): never asked again. */
export const FIXED = { staleTime: Number.POSITIVE_INFINITY } as const;
/** For a live status: asked again whenever a screen shows it, the last answer on screen meanwhile. */
export const LIVE = { staleTime: 0 } as const;

/** How AI runs now, or what is missing (`api.aiRuns`): asked whenever a screen that needs AI shows. */
export const aiRunsQuery = queryOptions({ queryKey: ["ai-runs"], queryFn: api.aiRuns, ...LIVE });

/** The reviews nit remembers and its version, for the Launchpad, the menu bar and Settings' repositories. */
export const launchpadQuery = queryOptions({ queryKey: ["launchpad"], queryFn: api.launchpad, ...LIVE });

/**
 * The pull requests that ask for your review. Asked again every minute while its screen is in
 * view, so a new request shows by itself; the server keeps GitHub's answer for half of that.
 */
export const waitingQuery = queryOptions({
  queryKey: ["waiting"],
  queryFn: () => api.waiting(),
  staleTime: 30_000,
  refetchInterval: 60_000,
});

/** Both sides of a file's text at this version of the review. */
export const fileQuery = (rev: string, path: string, prev?: string) =>
  queryOptions({ queryKey: ["file", rev, path, prev ?? ""], queryFn: () => api.file(path, prev), ...FIXED });

/** A file's outline; the old side only when the diff needs it. */
export const symbolsQuery = (rev: string, path: string, prev: string | undefined, withOld: boolean) =>
  queryOptions({
    queryKey: ["symbols", rev, path, prev ?? "", withOld],
    queryFn: () => api.symbols(path, prev, withOld),
    ...FIXED,
  });

/** What changed inside a file's changed lines, by syntax token. A failure means none: the word diff stays. */
export const tokenDiffQuery = (rev: string, path: string) =>
  queryOptions({ queryKey: ["token-diff", rev, path], queryFn: () => api.tokenDiff(path).catch(() => null), ...FIXED });

/**
 * What the change can break. A failure means nothing to show, not an error. Slow on a big change,
 * as the rating is: taking the signal, each is dropped once the review has a newer version.
 */
export const impactQuery = (rev: string) =>
  queryOptions({
    queryKey: ["impact", rev],
    queryFn: ({ signal }) => api.impact(signal).catch(() => null),
    ...FIXED,
    // A language server still reading the project: its exact uses come with a later answer.
    refetchInterval: (q) => (q.state.data?.settled === false ? 3000 : false),
  });

/**
 * How much the change asks of its reviewer, for the review's version and its co-review proposals:
 * both change what it says. A failure means no rating, not an error.
 */
export const ratingQuery = (rev: string, proposals: string) =>
  queryOptions({
    queryKey: ["rating", rev, proposals],
    queryFn: ({ signal }) => api.rating(signal).catch(() => null),
    ...FIXED,
  });

/**
 * How the base stands against the review. A failure means nothing to show, not an error. Not
 * fixed by the review's version: the base moves on its own.
 */
export const mergeQuery = (rev: string) =>
  queryOptions({ queryKey: ["merge", rev], queryFn: ({ signal }) => api.merge(signal).catch(() => null) });

/**
 * What git stopped in and the paths it left unmerged. Asked again every few seconds while an
 * operation is in progress: it moves in the terminal, not here.
 */
export const conflictsQuery = queryOptions({
  queryKey: ["conflicts"],
  queryFn: () => api.conflicts().catch(() => null),
  ...LIVE,
  refetchInterval: (q) => (q.state.data?.operation ? 4000 : false),
});

/** One unmerged path, read again whenever the view opens it. */
export const conflictFileQuery = (path: string) =>
  queryOptions({
    queryKey: ["conflict-file", path],
    queryFn: () => api.conflictFile(path),
    ...LIVE,
    retry: false,
  });

/** The identifiers on one line, for ⌘-hover links. A failure means none, not an error. */
export const identifiersQuery = (rev: string, at: At) =>
  queryOptions({
    queryKey: ["identifiers", rev, at.path, at.side, at.line],
    queryFn: () => api.identifiers(at).catch(() => []),
    ...FIXED,
  });

/**
 * What the language server says about a word, for the hover card. Only an answer is kept:
 * "nothing" may be a server that was busy, starting or had failed, so it is an error here, which
 * isn't kept, and the next rest on the word asks again. Nor is one that warns about the packages:
 * installing them changes nothing in the review, so the next rest asks whether the warning holds.
 */
export const hoverQuery = (rev: string, at: At, col: number) =>
  queryOptions({
    queryKey: ["hover", rev, at.path, at.line, col],
    queryFn: async () => {
      const answer = await api.hover(at, col);
      if (!answer.markdown) throw new Error("No answer yet");
      return { markdown: answer.markdown, packages: answer.packages ?? null };
    },
    staleTime: (q) => (q.state.data?.packages ? 0 : Number.POSITIVE_INFINITY),
    retry: false,
  });

// What the world outside the review says (a package registry): the same for every review, slow
// to ask and slow to change, so it is kept in IndexedDB for a day and read from there after a
// reload. Entries past their day are removed when the page is idle.
const ONE_DAY_MS = 24 * 60 * 60 * 1000;
const registryPersister = experimental_createQueryPersister({
  storage: idbStorage("nit", "queries"),
  maxAge: ONE_DAY_MS,
  prefix: "nit",
});
if (typeof window !== "undefined") runWhenIdle(() => void registryPersister.persisterGc());

/** A package's card from its registry. A failure isn't kept: the next ask goes out again. */
export const packageQuery = (eco: string, name: string, spec = "") =>
  queryOptions({
    queryKey: ["package", eco, name, spec],
    queryFn: () => api.packageInfo(eco, name, spec),
    staleTime: ONE_DAY_MS,
    gcTime: ONE_DAY_MS,
    retry: false, // the registry said no, or is away: say so now
    persister: registryPersister.persisterFn,
  });

// Asked of GitHub each time: opening or reloading About never shows an hour-old "Up to date".
/** A release's notes (`api.changes`): they don't change once out. */
export const changesQuery = (version: string | null) =>
  queryOptions({
    queryKey: ["changes", version],
    queryFn: () => api.changes(version),
    staleTime: Number.POSITIVE_INFINITY,
  });

export const aboutQuery = queryOptions({ queryKey: ["about"], queryFn: () => api.about(true), ...LIVE });
/** nit's own update while one runs, for a page with no live connection: asked every two seconds, GitHub not at all. */
export const updateStatusQuery = queryOptions({
  queryKey: ["about", "status"],
  queryFn: () => api.about(),
  ...LIVE,
  refetchInterval: 2000,
  retry: false,
});
export const claudeAuthQuery = queryOptions({
  queryKey: ["auth", "claude"],
  queryFn: api.auth,
  ...LIVE,
});
export const codexAuthQuery = queryOptions({
  queryKey: ["auth", "codex"],
  queryFn: api.codexAuth,
  ...LIVE,
});
export const agentsQuery = queryOptions({
  queryKey: ["agents"],
  queryFn: api.agents,
  ...LIVE,
});
/**
 * What an ACP agent offers, by the agent it was asked of. Asking starts the agent, so the answer
 * is kept for five minutes; "check again" asks anew.
 */
export const agentChoicesQuery = (agent: string, command: string) =>
  queryOptions({
    queryKey: ["agents", "choices", agent, command],
    queryFn: () => api.agentChoices(agent, command),
    staleTime: 5 * 60_000,
  });
/**
 * A source's models, as it lists them now. `asked` is what it is asked with (a key saved, an
 * address): a change of it asks again.
 */
export const modelsQuery = (source: string, asked: string) =>
  queryOptions({
    queryKey: ["ai", "models", source, asked],
    queryFn: () => api.models(source),
    staleTime: 5 * 60_000,
    retry: false,
  });
/** The GitHub account at the host of `repo`'s repository (a review's id; your latest review's when null). */
export const githubAccountQuery = (repo: string | null) =>
  queryOptions({ queryKey: ["github-account", repo ?? ""], queryFn: () => api.githubAccount(repo), ...LIVE });
export const compatibleKeyQuery = queryOptions({
  queryKey: ["compatible-key"],
  queryFn: api.compatibleKey,
  ...LIVE,
});

/** Your commands, and the ones in effect in `review`'s repository (yours alone when null). */
export const commandsQuery = (review: string | null) =>
  queryOptions({ queryKey: ["commands", review ?? ""], queryFn: () => api.commands(review), ...LIVE });

export type Outline = { new: Sym[] | null; old: Sym[] | null };
const NONE: Outline = { new: null, old: null };

/**
 * A file's outline, or undefined while it loads. One that can't be read is an empty outline
 * ("No outline for this file type"), not a wait that never ends.
 */
export function useOutline(path: string | undefined, prev?: string, withOld = true): Outline | undefined {
  const rev = useStore((s) => s.rev);
  const q = useQuery({ ...symbolsQuery(rev, path ?? "", prev, withOld), enabled: !!path });
  return q.isError ? NONE : q.data;
}

/** The merge, rebase, cherry-pick or revert in progress, asked again when the tree changes. */
export function useConflicts() {
  const rev = useStore((s) => s.rev);
  const stale = useStore((s) => s.stale);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new review version or a changed tree is when to ask again
  useEffect(() => void queryClient.invalidateQueries({ queryKey: conflictsQuery.queryKey }), [rev, stale]);
  return useQuery(conflictsQuery).data ?? undefined;
}

/** The co-review proposals as the rating's key reads them: each, and whether it was dismissed. */
export const proposalsKey = (drafts: readonly Draft[]) =>
  drafts
    .filter((d) => d.proposal)
    .map((d) => `${d.id}${d.proposal?.dismissed ? "-" : ""}`)
    .join();

/** How much the change asks of its reviewer; undefined until it is known. */
export function useRating() {
  const rev = useStore((s) => s.rev);
  const proposals = useStore((s) => proposalsKey(s.drafts));
  return useQuery(ratingQuery(rev, proposals)).data ?? undefined;
}

/**
 * Whether the base may still be merged in: not for a pull request that was merged or closed. Not
 * before nit has heard of the pull request either: a warning that then goes away is worse than a
 * late one.
 */
const takesBase = ({ github }: Pick<State, "github">) =>
  !!github && (github.status !== "ready" || github.pr.state === "OPEN");

/** What merging the base in would do; undefined until it is known, and when it won't be merged in. */
export function useMergeCheck() {
  const rev = useStore((s) => s.rev);
  const takes = useStore(takesBase);
  const merge = useQuery(mergeQuery(rev)).data ?? undefined;
  return takes ? merge : undefined;
}

/** The same as `useMergeCheck`, for the file list's marks, which read the store when drawn. */
export const mergeCheck = (s: Pick<State, "github" | "rev">) =>
  takesBase(s) ? (queryClient.getQueryData(mergeQuery(s.rev).queryKey) ?? undefined) : undefined;

/** The declarations of `path` that lines outside the change still use, by name. */
export function useImpact(path: string | undefined): Map<string, ImpactSymbol> | undefined {
  const rev = useStore((s) => s.rev);
  const q = useQuery({ ...impactQuery(rev), enabled: !!path });
  return useMemo(() => {
    const here = q.data?.symbols.filter((s) => s.path === path);
    return here?.length ? new Map(here.map((s) => [s.name, s])) : undefined;
  }, [q.data, path]);
}
