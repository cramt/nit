// nit's docs, for the website: each page in web/docs/pages/, in web/docs/toc.ts's order, with its
// keys drawn as a Mac shows them and its links pointing at the site's addresses. docs/site/ builds
// nit.sidwebworks.com from what this writes, and runs it before each build; the pages themselves
// are edited here, beside the actions their keys come from.
//   bun scripts/docs.ts [folder]   write them, by default into docs/site/src/content/pages
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { defaultKeys, forSite, parsePage } from "../web/docs/model";
import { TOC } from "../web/docs/toc";
import { keyLabelFor } from "../web/ui/keys";

const root = join(import.meta.dir, "..");
const out = resolve(root, process.argv[2] ?? "docs/site/src/content/pages");
// Marks a file this script wrote, so it only ever removes its own.
const MARK = "<!-- Written by nit's scripts/docs.ts from web/docs/pages/";

mkdirSync(out, { recursive: true });

const keys = defaultKeys(readFileSync(join(root, "web/commands/actions.tsx"), "utf8"));
const mac = (key: string) => keyLabelFor(key, true);

const written = new Set<string>();
let order = 0;
for (const { group, pages } of TOC) {
  for (const id of pages) {
    const page = parsePage(id, group, readFileSync(join(root, "web/docs/pages", `${id}.md`), "utf8"));
    // JSON strings are YAML strings too.
    const front = { title: page.title, group, order: order++, summary: forSite(page.summary, keys, mac) };
    const yaml = Object.entries(front)
      .map(([k, v]) => `${k}: ${JSON.stringify(v)}`)
      .join("\n");
    const file = `${id}.md`;
    writeFileSync(join(out, file), `---\n${yaml}\n---\n\n${MARK}${file}: edit it there. -->\n\n${forSite(page.body, keys, mac)}\n`);
    written.add(file);
  }
}

// A page taken out of the docs leaves the site too.
for (const file of readdirSync(out)) {
  if (!file.endsWith(".md") || written.has(file)) continue;
  if (readFileSync(join(out, file), "utf8").includes(MARK)) rmSync(join(out, file));
}
console.log(`Wrote ${written.size} pages to ${out}`);
