import { expect, test } from "bun:test";
import { packageAt, packageCardMarkdown, packagesOn } from "./packages";

/** The first package a line names, as "eco name spec". */
const describeFirstPackage = (path: string, line: string) => {
  const [p] = packagesOn(path, line);
  return p ? `${p.eco} ${p.name}${p.spec ? ` ${p.spec}` : ""}` : null;
};

test("bare imports are npm packages; paths, aliases and built-ins are not", () => {
  expect(describeFirstPackage("a.ts", `import { x } from "react";`)).toBe("npm react");
  expect(describeFirstPackage("a.tsx", `import x from "@tanstack/react-query/build";`)).toBe(
    "npm @tanstack/react-query",
  );
  expect(describeFirstPackage("a.js", `const fs = require('lodash/fp');`)).toBe("npm lodash");
  expect(describeFirstPackage("a.ts", `const m = await import("zod");`)).toBe("npm zod");
  for (const spec of ["./x", "../x", "node:fs", "~/x", "@/x", "#internal"])
    expect(describeFirstPackage("a.ts", `import x from "${spec}";`)).toBeNull();
  expect(describeFirstPackage("a.rs", `use serde::Deserialize;`)).toBeNull();
});

test("manifests name packages with the version as written", () => {
  expect(describeFirstPackage("package.json", `    "react": "^18.3.1",`)).toBe("npm react ^18.3.1");
  expect(describeFirstPackage("web/package.json", `    "@types/node": "workspace:*"`)).toBe(
    "npm @types/node workspace:*",
  );
  expect(describeFirstPackage("package.json", `  "version": "1.2.1",`)).toBeNull();
  expect(describeFirstPackage("package.json", `    "build": "vite build",`)).toBeNull();
  expect(describeFirstPackage("crates/nit/Cargo.toml", `serde = { version = "1", features = ["derive"] }`)).toBe(
    "cargo serde 1",
  );
  expect(describeFirstPackage("Cargo.toml", `globset = "0.4"`)).toBe("cargo globset 0.4");
  expect(describeFirstPackage("Cargo.toml", `globset.workspace = true`)).toBeNull();
  expect(describeFirstPackage("Cargo.toml", `gix = { workspace = true }`)).toBe("cargo gix");
  expect(describeFirstPackage("Cargo.toml", `core = { package = "nit-core", version = "0.1" }`)).toBe(
    "cargo nit-core 0.1",
  );
  expect(describeFirstPackage("Cargo.toml", `nit-core = { path = "../nit-core" }`)).toBeNull();
  expect(describeFirstPackage("Cargo.toml", `edition = "2021"`)).toBeNull();
  expect(describeFirstPackage("Cargo.toml", `[dependencies.tokio]`)).toBe("cargo tokio");
  expect(describeFirstPackage("go.mod", `\tgithub.com/spf13/cobra v1.8.0 // indirect`)).toBe(
    "go github.com/spf13/cobra v1.8.0",
  );
  expect(describeFirstPackage("go.mod", `go 1.22`)).toBeNull();
  expect(describeFirstPackage("cmd/main.go", `\t"golang.org/x/sync/errgroup"`)).toBe("go golang.org/x/sync/errgroup");
  expect(describeFirstPackage("cmd/main.go", `\t"fmt"`)).toBeNull();
  expect(describeFirstPackage("requirements.txt", `requests[socks]>=2.31,<3`)).toBe("pypi requests >=2.31,<3");
  expect(describeFirstPackage("requirements-dev.txt", `-r requirements.txt`)).toBeNull();
  expect(describeFirstPackage("pyproject.toml", `    "uvicorn[standard]>=0.30",`)).toBe("pypi uvicorn >=0.30");
  expect(describeFirstPackage("pyproject.toml", `httpx = "^0.27"`)).toBe("pypi httpx ^0.27");
  expect(describeFirstPackage("pyproject.toml", `name = "my-app"`)).toBeNull();
});

test("the package is the one under the word", () => {
  const line = `import { useQuery } from "@tanstack/react-query";`;
  expect(packageAt("a.ts", line, line.indexOf("@tanstack"), 5)?.name).toBe("@tanstack/react-query");
  expect(packageAt("a.ts", line, line.indexOf("useQuery"), 8)).toBeNull();
});

test("what a registry says is shown as text: no image of theirs is fetched, no link of theirs made", () => {
  const card = packageCardMarkdown(
    { eco: "npm", name: "left-pad", spec: "^1.0`0", col: 0, end: 8 },
    {
      eco: "npm",
      name: "left-pad",
      latest: "1.3.0",
      description: "pads ![x](https://t.example/p.png)\n<img src=y> [here](https://t.example)",
      license: "WTFPL",
      deprecated: "use *String.padStart*",
      links: [{ label: "Homepage", url: "https://a.example/x (y)" }],
    },
  );
  expect(card).toContain(
    "pads \\!\\[x\\]\\(https\\://t.example/p.png\\) \\<img src=y\\> \\[here\\]\\(https\\://t.example\\)",
  );
  expect(card).toContain("> **Deprecated.** use \\*String.padStart\\*");
  expect(card).toContain("[Homepage](https://a.example/x%20%28y%29)");
  expect(card).toContain("asked for `^1.0 0`");
});

test("a bare address or email in a registry's words doesn't become a link", () => {
  const card = packageCardMarkdown(
    { eco: "npm", name: "x", col: 0, end: 1 },
    {
      eco: "npm",
      name: "x",
      latest: null,
      license: null,
      deprecated: null,
      description: "see https://t.example, WWW.t.example or me@t.example",
      links: [],
    },
  );
  expect(card).toContain("see https\\://t.example, WWW\\.t.example or me\\@t.example");
});
