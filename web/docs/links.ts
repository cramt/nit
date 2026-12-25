import type { DocsPageId } from "./toc";

/**
 * nit's docs are on its website, under /docs/: docs/site/, built from pages/
 * here by scripts/docs.ts. nit opens them in the browser at the page for what you are doing.
 */
export const DOCS_URL = "https://nit.sidwebworks.com/docs";

/** A docs page's address, or the docs' first page. */
export function docsUrl(page?: DocsPageId) {
  return `${DOCS_URL}/${page ? `${page}/` : ""}`;
}

/** Opens a docs page in a tab of its own, so the review stays as it is. */
export function openDocs(page?: DocsPageId) {
  window.open(docsUrl(page), "_blank", "noopener");
}
