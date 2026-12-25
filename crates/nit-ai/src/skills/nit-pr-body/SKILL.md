---
name: nit-pr-body
description: Gather the facts for a pull request's body with nit's code tools (what really changed, what it can break, what CI and tests say, risky migrations and restated SQL) and write them in the user's PR format. Use when asked to "write the PR description", "write a PR body", "open a PR for this branch", "describe this change", or "update the PR description", in a repository nit's MCP server can read.
---

# Writing a pull request's body from nit's facts

A body is only as good as its facts. nit measures them: which changes are real and which only moved or reformatted, who uses what changed, which migration runs out of order. Gather them first, then write.

**If you have a skill for PR bodies (often called `pr`), its template, sections and tone win.** This skill only supplies the facts that go in them; don't add sections of your own. Without one, use the default format at the end.

## The order

1. **Point the tools at the branch.** `review` with `{"target": "here"}` for the branch you are on, or its name or pull request number. Its answer also holds what the change can break and its CI, used in steps 3 and 4. Note the base, the changed files, any file "new, dated before main's newest", and the current description if a pull request exists (you are updating it, not starting over).
2. **What changed, really.** `diff` with `{"at": "path"}` for each changed file. Leave out what it lists under "Skip, nothing real changed": a move or a reformat is not a change to describe, beyond "moved X to Y". For a migration, its first part says what each restated SQL function or view changes against the definition it replaces, or that it is new: describe that difference, not the whole body.
3. **What it can break.** The impact in review's answer (`impact` for more). Use `exact` counts as they are. Settle `by-name` rows with `symbol` (`"show": ["definition"]`) before quoting a number (see the skill nit-what-breaks); unsettled, leave them out rather than inflate the reach. A `removed` row with uses left is a bug to fix before opening, not a line in the body. A first line "Dated before main's newest" is the same: rename the migration to a later date, then write.
4. **What was tested.** The CI in review's answer (`checks` again later) when a pull request exists: which checks pass, which fail and why, which are still running. Add only the tests you ran in this session, by name, with their result. Never write "tested" for something nobody ran.
5. **Risks.** From the facts above: migrations (they don't roll back by reverting the code), a restated SQL function every caller now gets, a contract change with its exact callers, a removed export.
6. **Write.** Fill the template from steps 2–5. Keep every claim traceable to an answer; keep counts as the tools gave them.

## Where each fact goes in a typical `pr` template

| Fact | From | Section |
| --- | --- | --- |
| The real changes, as a short diff sketch or call tree | `diff` (real changes only) | Summary |
| A restated function's changed lines | `diff` on the migration | Summary, as a `diff` block |
| Tests and checks, before and after | `checks`, tests you ran | Evidence |
| Migrations, removed exports, contract changes | `review`'s file list, `impact` | Merge danger: one-way door |
| Who uses what changed, and how many | `impact` exact and settled rows | Merge danger: blast radius |

## Mistakes to avoid

- Describing moved or reformatted code as a change.
- Quoting a by-name row's raw count ("used in 17 places").
- Claiming a fix the diff doesn't make, or keeping an old description's claim the new commits dropped.
- Leaving SQL out because it is "just a migration".
- Disclosing a backdated migration or a broken `removed` use instead of fixing it.

## Default format (no `pr` skill)

```markdown
## What changed
<two to five lines; a diff sketch for a restated SQL function>

## What it can break
<the changed declarations other code uses, with exact counts, or "Nothing outside the change uses what it changes.">

## Tested
<checks: n passed, failures and why; tests run, by name>

## Risks
<migrations and whether they reverse; contract changes; or "None beyond the above.">
```
