# Contributing to nit

Bug reports and fixes are welcome. For a new feature or a change to how something works, open an issue first, so we can agree on it before you spend time on it.

## Set up

nit is one Rust binary (`crates/nit`) with its page built by Vite and embedded in it. Bun only builds the page and runs its tests. [mise](https://mise.jdx.dev) installs both at the right versions and runs the tasks.

```sh
mise install         # Rust and Bun at the versions nit pins
mise dev             # builds the page, then runs nit from source on this repository (mise dev -- <branch or pr>)
mise dev:ui          # the page with hot reload, beside a running nit: open a review at localhost:5173/r/<id>/
mise check           # what a pull request is checked for: format, lints, types and tests
mise e2e             # the browser tests, against a stand-in GitHub (e2e/README.md)
mise site:dev        # nit.sidwebworks.com with hot reload
mise install:local   # builds nit and installs it as yours; --pro asks for no licence key
```

`mise tasks` lists the rest. A nit you build has every feature. The official downloads ask for a licence key for the AI ones.

## Where things are

| | |
| --- | --- |
| `crates/nit/` | the binary: the command line and the background server it starts, each review's routes, the help, updates |
| `crates/nit-app/` | nit's own state on this machine: the store, settings, the keychain, the licence, the terminal |
| `crates/nit-ai/` | the reviewers' work: applying comments, co-review, questions, the reading guide, nit's tools over MCP |
| `crates/nit-repo/` | the repository and its host: git, GitHub, checkouts, snapshots, file categories, merges |
| `crates/nit-code/` | reading code for the page and the agent: outlines, definitions, references, search, token diffs |
| `crates/nit-core/` | the code engine: tree-sitter parsing, its queries, search, token diff |
| `crates/nit-agents/` | the agents nit drives and its own engine, behind one trait; knows nothing of a review |
| `crates/nit-lsp/` | code questions answered by a project's language server, behind one trait |
| `crates/nit-providers/` | the forge pull requests live on, behind one trait |
| `web/` | the page. `base/` and `platform/` hold state, services and server calls, `ui/` the shared pieces, and each other folder is one part of the page. `scripts/layers.ts` checks which may import which |
| `web/docs/pages/` | the docs: edit them here, and `docs/site/` is built from them |
| `docs/site/` | nit.sidwebworks.com |
| `e2e/` | the browser tests |

## Pull requests

- One topic for each pull request, and a test for what it fixes or adds.
- Run `mise check`, and `mise e2e` if you changed the page.
- Code copied or ported from elsewhere keeps its licence: add it to `licences/` and `scripts/notices.ts`.
- What you contribute is licensed as nit is, under the AGPL, version 3. Only send code you have the right to share.
