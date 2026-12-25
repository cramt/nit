import { glob } from "astro/loaders";
import { defineCollection } from "astro:content";
import { z } from "astro/zod";

// scripts/docs.ts writes these from web/docs/pages before each build: edit them there.
const pages = defineCollection({
	loader: glob({ pattern: "*.md", base: "./src/content/pages" }),
	schema: z.object({
		title: z.string(),
		group: z.string(),
		order: z.number(),
		/** What the page is for, under its title. May hold <kbd> keys. */
		summary: z.string(),
	}),
});

export const collections = { pages };
