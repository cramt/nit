// Renders an Open Graph card to a PNG response. @cf-wasm/og picks its Node build
// for sidwebworks.com (rendered at build time) and its Workers build for the blog.
import { ImageResponse } from "@cf-wasm/og";
import { card, type CardOptions } from "./card";
import mono from "./fonts/mono-400.woff?inline";
import sans from "./fonts/sans-400.woff?inline";
import serif from "./fonts/serif-400.woff?inline";

export type { CardOptions };

const bytes = (dataUrl: string) => Uint8Array.from(atob(dataUrl.split(",")[1]), (c) => c.charCodeAt(0)).buffer;
const fonts = [
	{ name: "Plex Serif", data: bytes(serif), weight: 400 as const, style: "normal" as const },
	{ name: "Plex Sans", data: bytes(sans), weight: 400 as const, style: "normal" as const },
	{ name: "Plex Mono", data: bytes(mono), weight: 400 as const, style: "normal" as const },
];

export function ogImage(options: CardOptions): Response {
	return new ImageResponse(card(options) as never, { width: 1200, height: 630, fonts });
}
