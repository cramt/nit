// The page's structure rules:
//   - layers: base -> platform -> features -> app; no import goes up, and ui imports only base and ui;
//   - time: a timer function is called only in web/base/async.ts;
//   - listeners: none attached when a file is imported (top level);
//   - state: no module-level `let`.
//   bun scripts/layers.ts --check   fail on any file that breaks one, and say which
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

const web = join(import.meta.dir, "..", "web");

const RANK: Record<string, number> = {
  base: 0,
  platform: 1,
  ui: 1,
  review: 2,
  settings: 2,
  search: 2,
  conversation: 2,
  ai: 2,
  commands: 2,
  launchpad: 2,
  docs: 2,
  app: 3,
  "main.tsx": 3,
};
const TIMER = /\b(setTimeout|setInterval|requestAnimationFrame|requestIdleCallback)\b/;
const TIME_FILE = "base/async.ts";

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) && !name.endsWith(".d.ts") ? [path] : [];
  });
}

const layerOf = (file: string) => relative(web, file).split("/")[0];

/** Each rule this file breaks, with the line it breaks it on. */
function violations(file: string): string[] {
  const name = relative(web, file);
  const layer = layerOf(file);
  const found: string[] = [];
  readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, index) => {
      const at = `web/${name}:${index + 1}`;
      const code = line.replace(/\/\/.*$/, "");
      if (/^\s*(\*|\/\*)/.test(line)) return;
      if (name !== TIME_FILE && TIMER.test(code)) found.push(`${at}: a timer outside base/async.ts`);
      if (/^\S.*\baddEventListener\b/.test(code)) found.push(`${at}: a listener attached when the file is imported`);
      if (/^let\s/.test(code)) found.push(`${at}: a module-level let`);
      const from = /\bfrom\s+["'](\.[^"']*)["']|\bimport\s*\(\s*["'](\.[^"']*)["']/.exec(code);
      const target = from?.[1] ?? from?.[2];
      if (!target) return;
      const imported = layerOf(resolve(dirname(file), target));
      if (RANK[imported] === undefined || RANK[layer] === undefined) return;
      const isUp = RANK[imported] > RANK[layer];
      const isUiReach = layer === "ui" && imported !== "ui" && imported !== "base";
      if (isUp || isUiReach) found.push(`${at}: ${layer} imports ${imported}, a layer above it`);
    });
  return found;
}

const broken = sources(web).flatMap(violations);
if (broken.length) {
  console.error(`The page's structure rules are broken (scripts/layers.ts says why):\n  ${broken.join("\n  ")}`);
  process.exit(1);
}
