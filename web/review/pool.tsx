import { preloadHighlighter, type SupportedLanguages } from "@pierre/diffs";
import { EditProvider, useWorkerPool, WorkerPoolContextProvider, type WorkerPoolOptions } from "@pierre/diffs/react";
// Pierre's worker from source, bundled by Vite, so nit's patch to Pierre reaches it too.
import DiffWorker from "@pierre/diffs/worker/worker.js?worker";
import { type ReactNode, useEffect } from "react";
import { HIGHLIGHT_AT_ONCE, withTokenDiff } from "../platform/lines";
import { queryClient, tokenDiffQuery } from "../platform/query";
import { getState, useStore } from "../platform/state";
import { ISuggestionService } from "../platform/suggestionService";
import { useTheme } from "../platform/themeService";
import { useService } from "../platform/useService";
import { neighboursOf } from "../platform/viewedService";
import { HIGHLIGHTER, langFor } from "./Code";

/**
 * Highlighting for every diff and file view. Pierre's recommended setup: Highlights on the
 * main thread for anything up to 100k characters (about 2ms), a worker for bigger files so a
 * 300 KB file paints plain text at once instead of blocking ~60ms. Results are cached by the
 * diff's cacheKey, so going back to a file is instant.
 */
const POOL: WorkerPoolOptions = {
  workerFactory: () => new DiffWorker(),
  poolSize: 2,
  // Highlights beats a worker round trip on anything this size; Shiki stays in the workers.
  ...(HIGHLIGHTER === "highlights" ? { mainThreadMaxCharacters: HIGHLIGHT_AT_ONCE } : {}),
};

/** The pool owns theme and token options; this keeps it on the chosen theme. */
function ThemeSync() {
  const pool = useWorkerPool();
  const { darkThemeName: dark, lightThemeName: light } = useTheme();
  useEffect(() => {
    void pool?.setRenderOptions({ theme: { dark, light } });
  }, [pool, dark, light]);
  // The review's languages load up front, so a file highlights on its first paint instead of
  // showing plain text while its language loads.
  const files = useStore((s) => s.files);
  const langs = [...new Set(files.map((f) => langFor(f.name)).filter(Boolean))].sort().join(",");
  useEffect(() => {
    if (!langs) return;
    void preloadHighlighter({
      themes: [dark, light],
      langs: langs.split(",") as SupportedLanguages[],
      preferredHighlighter: HIGHLIGHTER,
    }).catch(() => {}); // a language it can't load just stays plain, as before
  }, [langs, dark, light]);
  return null;
}

/**
 * The big files j, k and v open next, highlighted ahead in a worker: opened before that, one is
 * plain text until its worker answers.
 */
function HighlightAhead() {
  const pool = useWorkerPool();
  const { darkThemeName: dark, lightThemeName: light } = useTheme();
  const files = useStore((s) => s.files);
  const current = useStore((s) => s.current);
  const rev = useStore((s) => s.rev);
  const syntax = useStore((s) => s.prefs.inlineChanges === "syntax");
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new theme's colours are highlighted ahead too
  useEffect(() => {
    if (!pool) return;
    for (const i of neighboursOf(current, getState())) {
      const file = files[i];
      if (file.isPartial || pool.shouldHighlightOnMainThread(file)) continue;
      const drawn = async () => {
        const tokens = syntax ? await queryClient.ensureQueryData(tokenDiffQuery(rev, file.name)) : null;
        await pool.primeDiffHighlightCache(tokens ? withTokenDiff(file, tokens) : file);
      };
      drawn().catch(() => {}); // highlighted when it's opened, as before
    }
  }, [pool, files, current, rev, syntax, dark, light]);
  return null;
}

export function HighlightPool({ children }: { children: ReactNode }) {
  const { darkThemeName: dark, lightThemeName: light } = useTheme();
  return (
    <WorkerPoolContextProvider
      poolOptions={POOL}
      highlighterOptions={{
        theme: { dark, light },
        preferredHighlighter: HIGHLIGHTER,
        lineDiffType: "word-alt",
        // ⌘-click and link hover need per-token elements.
        useTokenTransformer: true,
      }}
    >
      <ThemeSync />
      <HighlightAhead />
      {children}
    </WorkerPoolContextProvider>
  );
}

/**
 * What a page that draws code needs around it: the highlighting pool and editing a suggestion
 * in place. Only the review and Settings mount it, so the Launchpad starts no highlighting
 * workers it would never use.
 */
export function CodeProviders({ children }: { children: ReactNode }) {
  const suggestions = useService(ISuggestionService);
  return (
    <HighlightPool>
      <EditProvider createEditor={suggestions.createEditor}>{children}</EditProvider>
    </HighlightPool>
  );
}
