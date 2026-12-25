import { render } from "astro:content";
import { docHref, getPages, plain } from "./pages";

/** What the search box looks through: each page's title, sections and words, built once per build. */
export type Entry = { href: string; title: string; summary: string; sections: { id: string; title: string }[]; text: string };

let built: Promise<Entry[]> | undefined;

export function searchIndex() {
	built ??= getPages().then(({ pages }) =>
		Promise.all(
			pages.map(async (page) => {
				const { headings } = await render(page);
				return {
					href: docHref(page.id),
					title: page.data.title,
					summary: plain(page.data.summary),
					sections: headings.filter((h) => h.depth === 2).map((h) => ({ id: h.slug, title: h.text })),
					text: plain(page.body ?? "").toLowerCase(),
				};
			}),
		),
	);
	return built;
}
