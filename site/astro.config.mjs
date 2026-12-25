// @ts-check
import sitemap from "@astrojs/sitemap";
import tailwindcss from "@tailwindcss/vite";
import { FONTS } from "./src/frame/fonts";
import { defineConfig, fontProviders } from "astro/config";

// nit.sidwebworks.com: nit's page (/) and its docs (/docs/), static, hosted on Cloudflare (static
// assets). The docs pages in src/content/pages are written from web/docs/pages before each build
// (`bun run docs`): edit them there. Set in Inter, nit's own typeface.
export default defineConfig({
	site: "https://nit.sidwebworks.com",
	trailingSlash: "always",
	fonts: [...FONTS, { provider: fontProviders.google(), name: "Inter", cssVariable: "--font-inter", weights: [400, 500, 600], styles: ["normal"], fallbacks: ["sans-serif"] }],
	// Code in nit's Night Owl, like the rest of the page.
	markdown: { shikiConfig: { theme: "night-owl" } },
	integrations: [sitemap()],
	vite: {
		plugins: [tailwindcss()],
	},
});
