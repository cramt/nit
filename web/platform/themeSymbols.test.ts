import { expect, test } from "bun:test";
import { colorUtils, normalizeThemeColors } from "@pierre/theming/color";
import { themes } from "@pierre/theming/themes";
import { deriveChromeVars } from "./themeService";

const contrastOnPanel = (fg: string, panel: string) => {
  const shown = colorUtils.compositeOverBg(fg, panel) ?? fg;
  return colorUtils.contrastRatio(colorUtils.relativeLuminance(shown) ?? 0, colorUtils.relativeLuminance(panel) ?? 0);
};

// The outline's kind letters must read on the panel: dark navy, dark violet, and light.
for (const name of ["night-owl", "catppuccin-mocha", "github-light", "solarized-light"]) {
  test(`${name}: every symbol kind reads on the outline's panel`, async () => {
    const theme = (await (await themes.getTheme(name))?.load()) as Parameters<typeof deriveChromeVars>[0];
    const colors = normalizeThemeColors(theme).colors ?? {};
    const panel = colors["sideBar.background"] ?? colors["editor.background"] ?? "#000000";
    const vars = deriveChromeVars(theme);
    // A kind the theme has no legible colour for keeps nit's own (tokens.css), which reads.
    for (const kind of ["function", "type", "class", "variable"]) {
      const color = vars[`--symbol-${kind}`];
      if (color) expect(contrastOnPanel(color, panel)).toBeGreaterThanOrEqual(3);
    }
  });
}

test("Night Owl's translucent removed red (#EF535090, 2.3:1) gives way to a red that reads, used opaque", async () => {
  const theme = (await (await themes.getTheme("night-owl"))?.load()) as Parameters<typeof deriveChromeVars>[0];
  const colors = normalizeThemeColors(theme).colors ?? {};
  expect(colors["gitDecoration.deletedResourceForeground"]).toBe("#EF535090");
  const vars = deriveChromeVars(theme);
  expect(vars["--red"].toLowerCase()).toBe("#ef5350");
  expect(contrastOnPanel(vars["--red"], colors["editor.background"] ?? "#000000")).toBeGreaterThanOrEqual(3);
});

// Added, removed and changed read on the code and the panel, or keep nit's own tokens.
for (const name of ["night-owl", "catppuccin-mocha", "github-light", "solarized-light"]) {
  test(`${name}: green, red and orange read on the code and the panel`, async () => {
    const theme = (await (await themes.getTheme(name))?.load()) as Parameters<typeof deriveChromeVars>[0];
    const colors = normalizeThemeColors(theme).colors ?? {};
    const code = colors["editor.background"] ?? "#000000";
    const panel = colors["sideBar.background"] ?? code;
    const vars = deriveChromeVars(theme);
    for (const kind of ["green", "red", "orange"]) {
      const color = vars[`--${kind}`];
      if (!color) continue; // nit's own token stands
      expect(color).not.toMatch(/^#[0-9a-f]{8}$/i);
      expect(Math.min(contrastOnPanel(color, code), contrastOnPanel(color, panel))).toBeGreaterThanOrEqual(3);
    }
  });
}

// The rules every theme's tokens keep (tokens.css): three tiers of text that stay three, text that
// reads on its tint, and a filled accent that carries its own text.
const blendOver = (panel: string, color: string, share: number) =>
  colorUtils.compositeOverBg(
    `${color}${Math.round(share * 255)
      .toString(16)
      .padStart(2, "0")}`,
    panel,
  ) ?? panel;
const derived = (await themes.getThemeNames()).filter((name) => !name.startsWith("pierre-"));

test("the bundled themes are all here", () => {
  expect(derived.length).toBeGreaterThan(20);
});

for (const name of derived) {
  test(`${name}: text tiers, text on tints and the filled accent all read`, async () => {
    const theme = (await (await themes.getTheme(name))?.load()) as Parameters<typeof deriveChromeVars>[0];
    const vars = deriveChromeVars(theme);
    const panels = [vars["--page"], vars["--canvas"], vars["--surface"]];
    const weakest = (color: string, on = panels) => Math.min(...on.map((panel) => contrastOnPanel(color, panel)));
    // Black or white is as clear as text gets: a tier that reached it has no further to go.
    const isAtTheLimit = (color: string) => /^#(000000|ffffff)$/i.test(color);

    expect(weakest(vars["--ink-3"])).toBeGreaterThanOrEqual(4);
    if (!isAtTheLimit(vars["--ink-2"]))
      expect(weakest(vars["--ink-2"])).toBeGreaterThanOrEqual(weakest(vars["--ink-3"]) * 1.3 - 0.01);
    if (!isAtTheLimit(vars["--ink"]))
      expect(weakest(vars["--ink"])).toBeGreaterThanOrEqual(weakest(vars["--ink-2"]) * 1.3 - 0.01);

    for (const kind of ["accent", "green", "orange", "red"]) {
      const color = vars[`--${kind}`];
      const ink = vars[`--${kind}-ink`];
      if (!color || !ink) continue; // nit's own token stands
      const tints = panels.map((panel) => blendOver(panel, color, 0.16));
      if (!isAtTheLimit(ink) && ink !== vars["--ink"]) expect(weakest(ink, tints)).toBeGreaterThanOrEqual(4.5);
    }
    if (vars["--accent-solid"])
      expect(contrastOnPanel(vars["--on-accent"], vars["--accent-solid"])).toBeGreaterThanOrEqual(4.5);
  });
}
