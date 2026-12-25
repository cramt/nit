---
name: nit-ci-to-diff
description: Match a pull request's failing CI checks to the lines it changes, with nit's checks and diff tools, and say which failures the change caused and which it didn't. Use when a PR has red checks, or when asked "why is CI failing", "is this failure mine", "did this PR break the build", "is this test flaky".
---

# Matching CI failures to the diff

nit's MCP server has a tool for each question: `checks` for CI, `diff` for what really changed, `symbol` for where a call leads, `impact` for what the change can break. Places are `path:line` in every answer and every input. `examples.md` beside this file sorts a real checks answer failure by failure: read it the first time.

## The order

1. **`checks`.** The pull request's checks on its head commit: a count line, then each failure with the lines it flagged (`path:line [level] message`, a test's whole assertion on the lines under it) and `log: gh run view --log-failed --job <id>`, then what is still running. On a branch with no pull request, it says so: there is nothing to match.
2. **For a failure without annotations, read its log** with the command checks gives. Take the `path:line` of each error out of it: a compiler error, a failing assertion, a lint rule. If gh isn't installed or signed in, say so and work from the check's summary.
3. **Ask whether the change touches each line.** `diff` with `{"at": "path"}` lists the real changed lines; a line it lists as only reformatted or only moved counts as unchanged. Where nit can't compare a file by syntax, it gives the plain diff.
4. **When the flagged line is unchanged, ask whether it reaches the change.** `symbol` with the name, the flagged line as `at` and `"show": ["definition"]` says where the call leads. A test that calls a changed function fails because of the change even though the test itself is untouched. `impact` lists what the change can break: a failing line among its uses is the change's.
5. **Sort every failure:**
   - Caused by the change: the flagged line is changed, or it reaches changed code. A finding, with the fix.
   - Unrelated: neither the line nor what it calls is touched. Most often the base was already failing, or the test is flaky. Say which you think, and that a rebase onto the current base or a rerun would tell.

## Mistakes to avoid

- Reading only the check's name or summary. The annotations and the log name the line.
- Calling a failure unrelated because the test file is untouched: the test calls into the change.
- Calling a failure the change's because it is in a changed file, when diff says that hunk only reformats.
- Leaving out a check that is still running, or one you couldn't read.
- Grepping the log by hand when checks already gave the annotation.

## Report

```markdown
**Caused by the change**
- <check>: `path:line` <error> — <the changed line it comes from, and the fix>

**Unrelated**
- <check>: `path:line` <error> — <why: untouched and reaches nothing changed; base failing or flaky>

**Not read**
- <checks still running, logs gh couldn't fetch>
```
