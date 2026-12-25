import { expect, test } from "bun:test";
import { COLORS } from "./tokens";

// oklch → sRGB hex (https://bottosson.github.io/posts/oklab/).
const hex = (L: number, C: number, H: number) => {
	const h = (H * Math.PI) / 180;
	const [a, b] = [C * Math.cos(h), C * Math.sin(h)];
	const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
	const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
	const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
	const rgb = [
		4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
		-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
		-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
	];
	const gamma = (x: number) => (x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055);
	return `#${rgb.map((x) => Math.round(Math.min(1, Math.max(0, gamma(x))) * 255).toString(16).padStart(2, "0")).join("")}`;
};

test("COLORS match the oklch tokens in global.css", async () => {
	const css = await Bun.file(new URL("styles/global.css", import.meta.url)).text();
	for (const [name, value] of Object.entries(COLORS)) {
		const [, L, C, H] = css.match(new RegExp(`--color-${name}: oklch\\(([\\d.]+)% ([\\d.]+) ([\\d.]+)\\)`))!;
		expect(value).toBe(hex(+L / 100, +C, +H));
	}
});
