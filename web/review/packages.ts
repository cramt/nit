/**
 * Which package a word names: a bare import in JavaScript, TypeScript or Go, or a dependency in
 * package.json, Cargo.toml, go.mod, requirements*.txt or pyproject.toml. Read from the one line,
 * so nothing is fetched to know it. ⌘-click on one opens its card (PackageCard.ts).
 *
 * One line at a time, so a manifest's section isn't known: any `"name": "^1.2"` pair in
 * package.json and any `name = "1.2"` in Cargo.toml counts, bar the keys that are never packages.
 * Read the file's sections on the server if a wrong card ever matters. Rust and Python imports
 * are identifiers, which the language server answers; their manifests are covered here.
 */
import type { PackageInfo } from "../platform/api";

export type Ecosystem = "npm" | "cargo" | "go" | "pypi";
export type Package = {
  eco: Ecosystem;
  name: string;
  /** The version or range as the manifest writes it; none from an import. */
  spec?: string;
  /** Where the name is on the line. */
  col: number;
  end: number;
};

const fileNameOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const SCRIPT_FILE = /\.(?:[cm]?[jt]sx?|vue|svelte|astro)$/;
const NPM_NAME = /^(?:@[a-z0-9~][\w.~-]*\/)?[a-z0-9~][\w.~-]*/i;
/** A version, range or protocol a dependency is given: not a script, a path or a description. */
const NPM_SPEC = /^(?:[\^~<>=]*\s*v?\d|\*$|latest$|next$|workspace:|catalog:|npm:)/;
const NOT_NPM = new Set(["version", "node", "npm", "pnpm", "yarn", "bun", "vscode"]);
const NOT_CRATE = new Set(
  "name version edition authors license description repository homepage documentation readme rust-version resolver publish path members default opt-level lto codegen-units debug panic strip keywords categories build links workspace package".split(
    " ",
  ),
);

function toPackage(eco: Ecosystem, line: string, name: string, from: number, spec?: string): Package | null {
  const col = line.indexOf(name, from);
  return col < 0 ? null : { eco, name, spec: spec || undefined, col, end: col + name.length };
}

/** Every package named on the line; `packageAt` picks the one under a column. */
export function packagesOn(path: string, line: string): Package[] {
  const file = fileNameOf(path);
  const out: (Package | null)[] = [];
  let m: RegExpExecArray | null;
  if (file === "package.json") {
    m = /^\s*"([^"]+)"\s*:\s*"([^"]*)"/.exec(line);
    if (m && NPM_NAME.exec(m[1])?.[0] === m[1] && NPM_SPEC.test(m[2]) && !NOT_NPM.has(m[1]))
      out.push(toPackage("npm", line, m[1], 0, m[2]));
  } else if (file === "Cargo.toml") {
    m = /^\s*\[(?:[\w.'"()=\s-]*\.)?(?:dev-|build-)?dependencies\.([\w-]+)\]/.exec(line);
    if (m) out.push(toPackage("cargo", line, m[1], line.lastIndexOf(".")));
    m = /^\s*([\w-]+)\s*=\s*(?:"([^"]*)"|\{(.*)\})/.exec(line);
    if (m && !NOT_CRATE.has(m[1])) {
      const table = m[3];
      // `foo = { package = "real-name", version = "1" }` is the crate real-name.
      const renamed = table ? /\bpackage\s*=\s*"([^"]+)"/.exec(table)?.[1] : undefined;
      const spec = m[2] ?? (table ? /\bversion\s*=\s*"([^"]+)"/.exec(table)?.[1] : undefined);
      // A string is a version requirement; a table is a crates.io crate unless it only points
      // at a path or a git repository.
      const published =
        m[2] !== undefined ? /^[\^~<>=*\d]/.test(m[2]) : !!spec || !/\b(?:path|git)\s*=/.test(table ?? "");
      if (published) out.push({ ...(toPackage("cargo", line, m[1], 0, spec) as Package), name: renamed ?? m[1] });
    }
  } else if (file === "go.mod") {
    m = /^\s*(?:require\s+|replace\s+)?([\w.-]+\.[a-z]+\/[\w./~-]+)\s+(v[\w.+-]+)/.exec(line);
    if (m) out.push(toPackage("go", line, m[1], 0, m[2]));
  } else if (/^requirements[\w.-]*\.txt$/.test(file) || /(^|\/)requirements\/[\w.-]+\.txt$/.test(path)) {
    m =
      /^\s*([A-Za-z0-9][\w.-]*)(?:\[[^\]]*\])?\s*((?:[=<>!~]=?|===)\s*[\w.*+!-]+(?:\s*,\s*[=<>!~]=?\s*[\w.*+!-]+)*)?/.exec(
        line,
      );
    if (m && !line.trimStart().startsWith("-")) out.push(toPackage("pypi", line, m[1], 0, m[2]));
  } else if (file === "pyproject.toml") {
    // A requirement string in a list: "requests>=2.31", 'uvicorn[standard]'.
    m = /^\s*["']([A-Za-z0-9][\w.-]*)(?:\[[^\]]*\])?\s*((?:[=<>!~]=?)[^"';]*)?(?:;[^"']*)?["']\s*,?\s*$/.exec(line);
    if (m) out.push(toPackage("pypi", line, m[1], 0, m[2]?.trim()));
    // Poetry's table: requests = "^2.31".
    m = /^\s*([A-Za-z0-9][\w.-]*)\s*=\s*"([\^~<>=*\d][^"]*)"/.exec(line);
    if (m && !NOT_CRATE.has(m[1]) && m[1] !== "python" && m[1] !== "requires-python")
      out.push(toPackage("pypi", line, m[1], 0, m[2]));
  } else if (SCRIPT_FILE.test(file)) {
    const spec = /(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*)(["'])([^"']+)\1/g;
    for (m = spec.exec(line); m; m = spec.exec(line)) {
      // Bare only: not a relative path, an alias (~/, #, @/) or a built-in (node:, bun:).
      const name = /^[.#~/]|^@\/|:/.test(m[2]) ? undefined : NPM_NAME.exec(m[2])?.[0];
      if (name) out.push(toPackage("npm", line, name, m.index));
    }
  } else if (file.endsWith(".go")) {
    m = /^\s*(?:import\s+)?(?:[\w.]+\s+)?"([\w.-]+\.[a-z]+\/[^"\s]+)"\s*$/.exec(line);
    if (m) out.push(toPackage("go", line, m[1], 0));
  }
  return out.filter((p): p is Package => p !== null);
}

/** The package the word starting at `col` (and `length` long) names, if it names one. */
export function packageAt(path: string, line: string, col: number, length = 1): Package | null {
  return packagesOn(path, line).find((p) => col < p.end && col + length > p.col) ?? null;
}

const REGISTRY = { npm: "npm", cargo: "crates.io", go: "Go modules", pypi: "PyPI" } as const;

/**
 * A registry's words as plain text in the card's Markdown: what an author wrote in a description
 * or a deprecation notice is shown, never run (no image fetched from their server, no link of
 * theirs, not even a bare address or email GFM would make one), and stays on one line.
 */
const plain = (text: string) =>
  text
    .replace(/\s+/g, " ")
    .replace(/[\\`*_[\](){}<>#!|~:@]/g, "\\$&")
    .replace(/(www)\./gi, "$1\\.");
/** Inside a code span, where only a backtick could end it. */
const code = (text: string) => text.replace(/[`\n]/g, " ");
/** A link target: a web address with nothing that would end the link. */
const target = (url: string) => encodeURI(url).replace(/[()]/g, (c) => `%${c.charCodeAt(0).toString(16)}`);

/** The card's text for a package: what the manifest asks for, and what its registry says once it has answered. */
export function packageCardMarkdown(p: Package, info?: PackageInfo, error?: string) {
  const facts = [
    `**${plain(p.name)}**`,
    info?.latest ? `\`${code(info.latest)}\`` : null,
    info?.license ? plain(info.license) : null,
    p.spec ? `asked for \`${code(p.spec)}\`` : null,
  ].filter(Boolean);
  const lines = [facts.join(" · ")];
  if (info?.deprecated) lines.push(`> **Deprecated.** ${plain(info.deprecated)}`);
  if (info?.description) lines.push(plain(info.description));
  if (info) lines.push(info.links.map((l) => `[${plain(l.label)}](${target(l.url)})`).join(" · "));
  else lines.push(error ? plain(error) : `Asking ${REGISTRY[p.eco]}…`);
  return lines.join("\n\n");
}
