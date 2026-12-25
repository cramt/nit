// Open Graph card shared by sidwebworks.com and the blog: 1200×630, the site's
// dark palette, IBM Plex Serif title, as a satori element tree.

import { COLORS } from "../frame/tokens";

// The glow theme (global.css and Glow.astro) as hex: a navy wash and sky-blue light over the
// usual near-black, with blue-grey text and sky-blue accents.
const GLOW = {
	background:
		"radial-gradient(ellipse at 6% 0%, rgba(90,205,249,0.22), rgba(39,139,219,0.1) 30%, transparent 62%), " +
		"radial-gradient(ellipse at 96% 0%, rgba(90,205,249,0.1), transparent 45%), " +
		`linear-gradient(to bottom, #0a152a, rgba(10,21,42,0.6) 45%, ${COLORS.bg})`,
	muted: "#a1a9b0",
	dim: "#6d767e",
	accent: "#73d4ff",
	rail: "1px solid rgba(186,222,255,0.1)",
};
const PLAIN = {
	background: "radial-gradient(circle at 85% 20%, rgba(255,255,255,0.05), transparent 45%)",
	muted: COLORS.muted,
	dim: COLORS.dim,
	accent: COLORS.fg,
	rail: "1px solid rgba(255,255,255,0.07)",
};

type Node = { type: string; props: Record<string, unknown> & { children?: unknown } };
const h = (type: string, style: Record<string, unknown>, children?: unknown): Node => ({
	type,
	props: { style, children },
});

// Shorten to n characters at a word boundary, dropping trailing "..." from the source.
const clip = (s: string, n: number) => {
	const t = s.replace(/[.…\s]+$/, "");
	if (t.length <= n) return t === s.trim() ? t : `${t}…`;
	return `${t.slice(0, t.lastIndexOf(" ", n)).replace(/[,;:]$/, "")}…`;
};

export interface CardOptions {
	/** Small mono label top-left, e.g. the domain. */
	site: string;
	/** Small mono label top-right, e.g. "post · 3 min read". */
	eyebrow?: string;
	title: string;
	subtitle?: string;
	/** Bottom-left line. */
	footer?: string;
	/** "glow": the blog's navy and sky-blue theme. */
	theme?: "glow";
	/** A product card: its icon (a data URL) beside the title, and a screenshot (a data URL) that runs off the right edge. */
	product?: { icon: string; screenshot: string; width: number; height: number };
}

const img = (src: string, width: number, height: number, style: Record<string, unknown>): Node => ({
	type: "img",
	props: { src, width, height, style },
});

/** A thing I made: icon and name on the left, what it looks like on the right. */
function productCard({ site, eyebrow, title, subtitle, footer, product }: CardOptions & { product: NonNullable<CardOptions["product"]> }): Node {
	const shot = { width: 780, height: Math.round((780 * product.height) / product.width) };
	return h(
		"div",
		{
			width: "100%",
			height: "100%",
			display: "flex",
			backgroundColor: COLORS.bg,
			backgroundImage:
				"radial-gradient(circle at 18% 42%, rgba(92,150,255,0.16), transparent 38%), radial-gradient(circle at 85% 20%, rgba(255,255,255,0.05), transparent 45%)",
			color: COLORS.fg,
			fontFamily: "Plex Sans",
		},
		h(
			"div",
			{
				position: "relative",
				display: "flex",
				flexDirection: "column",
				justifyContent: "space-between",
				flexGrow: 1,
				margin: "0 72px",
				padding: "56px 56px",
				borderLeft: PLAIN.rail,
				borderRight: PLAIN.rail,
				overflow: "hidden",
			},
			[
				h("div", { display: "flex", justifyContent: "space-between", fontFamily: "Plex Mono", fontSize: 22, color: PLAIN.dim }, [
					h("span", {}, site),
					h("span", {}, eyebrow ?? ""),
				]),
				h("div", { display: "flex", flexDirection: "column", gap: 22, width: 400 }, [
					img(product.icon, 96, 96, { width: 96, height: 96 }),
					h("div", { fontFamily: "Plex Serif", fontSize: 104, lineHeight: 1, letterSpacing: -4 }, title),
					subtitle ? h("div", { fontSize: 27, lineHeight: 1.4, color: PLAIN.muted }, clip(subtitle, 90)) : h("div", {}, ""),
				]),
				footer
					? h("div", { display: "flex", alignItems: "center", gap: 14, fontFamily: "Plex Mono", fontSize: 22, color: PLAIN.dim }, [
							h("div", { width: 10, height: 10, borderRadius: 999, backgroundColor: "#7cc4ff" }),
							h("span", {}, footer),
						])
					: h("div", {}, ""),
				img(product.screenshot, shot.width, shot.height, {
					position: "absolute",
					left: 520,
					top: 128,
					width: shot.width,
					height: shot.height,
					borderRadius: 16,
					border: "1px solid rgba(255,255,255,0.12)",
					boxShadow: "0 30px 80px rgba(0,0,0,0.65)",
				}),
			],
		),
	);
}

export function card(options: CardOptions): Node {
	if (options.product) return productCard({ ...options, product: options.product });
	const { site, eyebrow, title, subtitle, footer, theme } = options;
	const size = title.length > 60 ? 58 : title.length > 36 ? 68 : 84;
	const look = theme === "glow" ? GLOW : PLAIN;
	return h(
		"div",
		{
			width: "100%",
			height: "100%",
			display: "flex",
			backgroundColor: COLORS.bg,
			backgroundImage: look.background,
			color: COLORS.fg,
			fontFamily: "Plex Sans",
		},
		h(
			"div",
			{
				display: "flex",
				flexDirection: "column",
				justifyContent: "space-between",
				flexGrow: 1,
				margin: "0 72px",
				padding: "56px 56px",
				borderLeft: look.rail,
				borderRight: look.rail,
			},
			[
				h("div", { display: "flex", justifyContent: "space-between", fontFamily: "Plex Mono", fontSize: 22, color: look.dim }, [
					h("span", {}, site),
					h("span", {}, eyebrow ?? ""),
				]),
				h("div", { display: "flex", flexDirection: "column", gap: 24 }, [
					h("div", { fontFamily: "Plex Serif", fontSize: size, lineHeight: 1.08, letterSpacing: -size * 0.035 }, clip(title, 110)),
					subtitle
						? h("div", { fontSize: 28, lineHeight: 1.45, color: look.muted, maxWidth: 940 }, clip(subtitle, 120))
						: h("div", {}, ""),
				]),
				footer
					? h("div", { display: "flex", alignItems: "center", gap: 14, fontFamily: "Plex Mono", fontSize: 22, color: look.dim }, [
							h("div", { width: 10, height: 10, borderRadius: 999, backgroundColor: look.accent }),
							h("span", {}, footer),
						])
					: h("div", {}, ""),
			],
		),
	);
}
