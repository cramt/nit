import { type CollectionEntry, getCollection } from "astro:content";

export type Page = CollectionEntry<"pages">;

/** A docs page's address. The docs live under /docs/; nit's page is the site's home. */
export const docHref = (id: string) => `/docs/${id}/`;

/** The pages in nit's order (nit's web/docs/toc.ts), and their groups in the order they first come. */
export async function getPages() {
	const pages = (await getCollection("pages")).sort((a, b) => a.data.order - b.data.order);
	const groups = [...new Set(pages.map((p) => p.data.group))].map((name) => ({
		name,
		pages: pages.filter((p) => p.data.group === name),
	}));
	return { pages, groups };
}

/** Text as search reads it: no tags, no Markdown marks, one space between words. */
export const plain = (text: string) =>
	text
		.replace(/<!--[\s\S]*?-->/g, " ")
		.replace(/<[^>]+>/g, " ")
		.replace(/[`*_#>|[\]()]/g, " ")
		.replace(/\s+/g, " ")
		.trim();
