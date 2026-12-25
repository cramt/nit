---
name: nit-library-source
description: Check a claim about a dependency (what a function returns, throws or accepts, a default, a version's behaviour) against the dependency's own source at the version the project uses, with nit's source tool, instead of memory or docs. Use when a review or a change depends on how a library behaves, or when asked "does this library throw here", "what's the default", "did this change in v3", "is this how X works".
---

# Checking a claim against a library's source

nit's `source` tool (the nit MCP server) reads a dependency's own code at the version the project uses: the copy installed for the checkout (node_modules, the cargo registry, Go's module cache, a virtualenv), or, when nit is allowed to fetch, the package's repository cloned at that version's tag.

## The order

1. **Say the claim in one sentence** before reading: "`NonRetriableError` stops inngest from retrying the step." A claim you can't state can't be checked.
2. **Find it.** `source` with `{"package": "inngest", "find": "NonRetriableError"}`: the lines of the package that contain the name, where the package is and which version. Name the ecosystem when it isn't the checkout's own (`npm:`, `cargo:`, `go:`, `pypi:`), and a version when the claim is about one (`inngest@3.21.0`). With neither `find` nor `at`, it gives where the package is and its top level.
3. **Read the lines that decide it.** `{"package": "inngest", "at": "src/components/NonRetriableError.ts:1-60"}`: the branch that throws, the default that is set, the value that is returned. Follow the call one level further if the answer is there. For JavaScript and TypeScript, the `.d.ts` is the contract and the `.js` the behaviour: when they disagree, the `.js` is what runs.
4. **Check the version.** The answer names it; it must be the one the project uses. A fetched copy says when it is a default branch rather than the version's tag: then the code may be newer than what runs.

## When source can't

- Fetching is off, or the registry names no repository: read the installed copy with your own file reading if there is one (for C and C++ from Homebrew, `$(brew --prefix <formula>)/include`), or say the claim is unchecked.
- A vendored copy inside the repository (`vendor/`, `third_party/`) is the repository's own: `search` with `"files": true`, and `read`.

## Mistakes to avoid

- Answering from memory or a blog post when the installed version is one call away.
- Reading the latest release on GitHub when the lockfile pins an older one.
- Stopping at a type declaration that says what a function may do, without the code that does it.

## Report

```markdown
**Claim:** <one sentence>
**Holds | Doesn't hold | Partly:** <why, in one or two sentences>
**Source:** `<package>@<version>` `path:start-end`
```
