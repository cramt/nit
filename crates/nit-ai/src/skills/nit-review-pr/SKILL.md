---
name: nit-review-pr
description: Review a pull request or branch end to end with nit's code tools (review, impact, diff, symbol, read, search and checks of the nit MCP server): what it can break, its CI, its real diff including SQL migrations, the callers of what changed, then the hunt for what is wrong and its structure. Use when asked to "review this PR", "review #2307", "look at this branch", "is this ready to merge", "check the review open in nit", or given a pull request's URL.
---

# Reviewing a pull request with nit

nit's tools read the change by syntax, imports and language servers, and answer for the pull request's checkout (which may not be the folder you are in). Read code only through them: `diff` instead of git diff, `read` instead of cat, `symbol` and `search` instead of grep. Places are `path:line` in every answer and input. Make independent calls together in one turn.

## The order

1. **`review`** with the change as `target` (`"2307"`, a URL, a branch, `"here"`). Its first section, "Check and report these", is nit's own findings: verify and report each. Then the files, the description, what it can break and CI. The description says what the author meant: read it for that, not as a list of every change. If it is another branch's work, say so and call `review` with the right number. A line saying nit uses "the worktree that already has this branch" means its uncommitted files are someone's, not the author's.
2. **What it can break** (in review's answer). Read each row's `change` first: for `signature` and `returns` the uses can break; for `throws` and `literal` what reads the value is listed (status checks, catches, message matches, specs that declare it), not its callers. Trust `exact` rows; check `by-name` uses with `symbol` (`{"name": "loader", "at": "routes/item.tsx:40", "show": ["definition"]}`) before counting them. More rows: `impact` with `kinds` or `scope` (`{"kinds": ["throws", "literal"], "scope": "src/"}`); method: the skill nit-what-breaks. A red check is often the one real problem: `checks` has the lines it flags, and nit-ci-to-diff matches them to the change.
3. **The real diff.** `diff` with `{}` gives the whole change, most important first; `{"at": ["db/migrations/0042_pay.sql", "src/pay.ts"]}` gives those files. Skip what it sets aside as formatting or moves. A migration's restated function comes as its difference from the definition it replaces: check that only the lines meant to change did. SQL is code.
4. **Callers of changed behaviour.** `symbol` (`{"name": "pay", "at": "src/pay.ts:12", "show": ["callers"]}`) for each function whose behaviour changed (new return, throw or side effect), and `read` each call (`{"at": "src/checkout.ts:30-48"}`). Several questions at once: `search` (`{"find": ["Rate limit exceeded", "status === 429"]}`).
5. **The hunt.** Go through what you have read by "What to hunt" below, in its order.
6. **Structure and quality,** only after correctness: `structure.md`, and your own skills that fit the change (name the skill each finding comes from).

## What to hunt

Bugs first, then the three places they hide. Each row is a question to put to the change, not a pattern to match.

| What | The question | How to check |
| --- | --- | --- |
| Bugs | Which input or state gives a wrong result, a crash, lost data, a hole, a race, a broken caller? | Walk the trigger from where it comes in ("Every claim is checked") |
| States nothing handles | Do flags, nullable fields or a status value together say what state a thing is in? Write the states the code can reach. Does each have a handler, and can two flags be set that never should be together? Did the change add a state (a new status, a new flag, a new `null`) that an older `switch`, `if` chain or query doesn't know? | `search` for the status value or the flag; `symbol` on the field for every place that reads it; `read` each place that branches on it |
| One rule, two ways | Does the change check, default, round, order or name something one way here and another way next door? One path validates and its sibling doesn't; a fix lands at one of several copies; client and server, or code and SQL, disagree; one caller handles the empty case and the next doesn't | `search` for the sibling by its key call or literal; `symbol` with `show: ["callers"]` on what was fixed; `read` both sides |
| Claims nothing checked | A cast, a non-null assertion, an `unwrap`, a default (`?? 0`) or a broad type (`any`, `unknown`, a bare map) that says a value is something no line made sure of; an error caught and dropped; a test that mocks what it tests, or asserts nothing the change could break | `symbol` with `show: ["type"]` for what the value really is; `read` where it comes from; for a test, what it asserts against the change |

Report one with what it costs: the state a user can reach and what they see, the two answers two paths give one input, the wrong value the unchecked claim lets through. The pattern alone is not a finding.

The description is not on this list. What it leaves out is not a finding: a description is a summary. A fix or a behaviour it claims that the code doesn't have is a bug like any other, reported on the line where it should be.

## How deep

Weigh the reading by what the change can reach. Mostly new files: spend the time on the new logic (edge cases, errors, tests). A small change to a widely used function: most of the work is its callers. A migration that restates a function: the restated body against the one it replaces, and every caller of it in SQL and in `.rpc(...)`.

## Every claim is checked

A finding is something you saw happen in the code, not something that looks likely. Before you report one:

- **Walk its trigger through the code.** Start where the input comes in and pass every condition, guard and caller on the way to the line that goes wrong. Read the guard itself, not its name. If anything on the way stops it (an `if`, an early return, a caller that never passes that value), it is not a finding: it goes under "Looked wrong but holds", with the line that stops it.
- **Someone else's claim is a lead.** That includes another reviewer's, a subagent's, an earlier pass's and nit's own "Check and report these". Read the code it points at yourself, every one, before you report it or let it go.
- **Nothing a tool reaches is "Not checked".** A type or a definition is one `symbol` call, a caller one `read`, CI one `checks`: make the call. "Not checked" is only for what no tool reaches, a check still running or code outside the checkout, with what you tried.
- **Say only what you did.** "Read" means you read those lines. Name a file you skimmed or sampled as such, with what you looked at. "CI is green" means no check failed or is still running: passed and skipped both count. Give the counts by state.
- **Still worth raising but not confirmed?** Ask it as a question, never as something to fix.

## Mistakes agents made reviewing with nit

| Mistake | Instead |
| --- | --- |
| Skipped an item of "Check and report these" | Each is a claim nit checked: verify it and report it, or say why it holds |
| Read 252 by-name callers when only a thrown Response's body changed | The `throws` row lists what reads that value |
| Took a `by-name` row's uses as callers | `symbol` with `show: ["definition"]` at each use |
| Read an import line as a call site | Find the call in that file |
| Fell back to git diff, grep, cat | `diff`, `search`, `symbol`, `read` |
| Diffed a restated SQL function against an old migration by hand | `diff` on the migration |
| Reported what the description doesn't mention | A description is a summary. Only a claim the code contradicts is a finding |
| Reported a subagent's or another reviewer's finding as fact | Read the code yourself before you report it or clear it |
| Left a type, a caller, a file or CI under "Not checked" | One `symbol`, `read` or `checks` call answers it: make it |
| Called a value wrong without reading the condition that decides whether it is used | Follow it to where it is used: an `if (trackedEntityId)` can make it harmless |
| Wrote "CI is green" or "spot-checked every route" | The counts by state, and which you read |

## Report

```markdown
**Verdict:** Ready to merge | Needs changes | Blocked: <one line why>

**Findings**
1. `path:line` [correctness|state|inconsistency|unchecked|migration|ci|contract|rules|structure (skill)] What is wrong, the trigger you walked through the code, and the fix. Only what you confirmed; check the rest until it is a finding, a question or holds.

**Checked**
- Read: <files, and the SQL functions diffed>
- Traced: <e.g. `getJobCosts`'s 6 exact uses>
- Looked wrong but holds: <what, and why>
- Untested: <changed behaviour no test in the change touches>
- Not checked: <only what no tool reaches, and what you tried: a check still running>
```

Most serious finding first. A review with no findings that says what it covered is a result.

Asked to put the findings in nit (or in the review, as drafts), `comment` adds them on their lines, all in one call. The reviewer accepts each in nit; nothing is posted.
