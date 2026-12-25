import { BLOG_URL } from "./links";

// Live search for the command palette on both sites: the blog answers
// /search.json?q=… with SearchResult[] (absolute URLs), and the palette renders them.
export const SEARCH = {
	endpoint: `${BLOG_URL}/search.json`,
	placeholder: "Search posts and the scrapbook, or jump somewhere…",
};
export const SEARCH_MIN_CHARS = 2;

export type SearchResult = { title: string; url: string; kind: string };
