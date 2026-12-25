import { fontProviders } from "astro/config";

/** IBM Plex (Latin, upright only, as before), downloaded at build time and served from each site. Head.astro loads it. */
export const FONTS = [
	{ provider: fontProviders.google(), name: "IBM Plex Sans", cssVariable: "--font-plex-sans", weights: [400, 500, 600], styles: ["normal"], fallbacks: ["sans-serif"] },
	{ provider: fontProviders.google(), name: "IBM Plex Serif", cssVariable: "--font-plex-serif", weights: [400], styles: ["normal"], fallbacks: ["serif"] },
	{ provider: fontProviders.google(), name: "IBM Plex Mono", cssVariable: "--font-plex-mono", weights: [400, 500], styles: ["normal"], fallbacks: ["monospace"] },
];
