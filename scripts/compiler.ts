// Every component and hook in web/ is compiled by the React Compiler. One it can't compile is left
// as written, without the memoizing the rest of the page relies on, and nothing says so: the
// page still works, only slower. This runs the compiler vite.config.ts runs and fails on any it
// would skip, with its reason and the line.
import { transform } from "oxc-transform-react";

const root = `${import.meta.dir}/..`;
const skipped: string[] = [];
for await (const rel of new Bun.Glob("web/**/*.{ts,tsx}").scan(root)) {
  if (rel.includes(".test.") || rel.endsWith(".d.ts")) continue;
  const code = await Bun.file(`${root}/${rel}`).text();
  const { errors } = await transform(`${root}/${rel}`, code, {
    jsx: { runtime: "automatic" },
    reactCompiler: { reportDiagnostics: true, panicThreshold: "none" },
    sourcemap: false,
  });
  for (const e of errors) skipped.push(`${rel}\n${e.codeframe ?? e.message}`);
}
if (skipped.length) {
  console.error(`The React Compiler would leave ${skipped.length} as written (scripts/compiler.ts):\n\n${skipped.join("\n\n")}`);
  process.exit(1);
}
