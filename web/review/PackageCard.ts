import type { IHoverService } from "../platform/hoverService";
import { packageQuery, queryClient } from "../platform/query";
import { type Package, packageAt, packageCardMarkdown } from "./packages";

/**
 * ⌘-click on a package's name (a dependency in a manifest, a bare import) opens its card: the
 * latest version, what it is, its licence, and links to its registry page (npmx for npm,
 * crates.io and docs.rs, pkg.go.dev, PyPI). The registry is asked only on that click, by nit's
 * server, with the package's name and nothing else; an answer is kept for a day (TanStack Query, in
 * IndexedDB across reloads).
 */

/** The package the word names, read from its line in the code. */
export function packageOf(el: Element, path: string, col: number): Package | null {
  const line = el.closest("[data-line]")?.textContent;
  return line ? packageAt(path, line.replace(/\n$/, ""), col, el.textContent?.length || 1) : null;
}

/** Opens the card for the package under the word, if it names one; says whether it did. */
export function openPackage(hover: IHoverService, el: Element, path: string, col: number): boolean {
  const p = packageOf(el, path, col);
  if (!p) return false;
  const query = packageQuery(p.eco, p.name, p.spec);
  // The click pins the card with what is in memory, or with who is being asked. The answer then
  // fills that card in only if it is still the one showing: put away meanwhile, it stays away.
  hover.pinCard(el, packageCardMarkdown(p, queryClient.getQueryData(query.queryKey)));
  queryClient.fetchQuery(query).then(
    (info) => hover.updatePinnedCard(el, packageCardMarkdown(p, info)),
    (e) =>
      hover.updatePinnedCard(
        el,
        packageCardMarkdown(p, undefined, e instanceof Error ? e.message : "The registry couldn't be reached."),
      ),
  );
  return true;
}
