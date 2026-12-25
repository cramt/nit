# Structure and quality

The pass after correctness. A change can be right and still leave the code harder to change next time. Judge the change, not the whole repository: what it adds, and what it leaves behind.

## What to look for, and how nit finds it

| Problem | The question | How to check |
| --- | --- | --- |
| Duplication | Does the repository already have this? A helper, a type, a query, a constant the change writes again | `symbol` and `search` for the new function's key call or literal; `search` with `files: true` for a module of that name; `read` of the module next door (its path alone lists its declarations) |
| Two jobs | Does one new function or file do two things that change for different reasons (fetch and format, parse and persist, a component that also owns data loading)? | `read` with the path: a long function, or a file whose declarations fall into two groups |
| Needless abstraction | A wrapper that only passes through, an interface with one implementation, an option nothing sets | `symbol` with `show: ["callers"]` on it: one caller, always the same arguments |
| Leaky abstraction | Callers that now reach into another module's internals, or a general function that took a parameter only one caller understands | `diff` of the callers; `symbol` on what they reach |
| Tangled dependencies | Stable code that now imports something more volatile; a cycle; a feature split so one change needs several folders | The imports in `diff`'s real changes; `symbol` on each new import |
| Names that hide intent | A name that says how, not what (`data2`, `handleStuff`, `processJob` for something that posts WIP) | `symbol` with `show: ["type"]` for what it really is; the call sites in `impact` |
| Dead code left behind | What the change replaced but didn't delete: an old function, a flag, a branch no input reaches | impact's "Also changed, used nowhere outside the change"; `symbol` on what the old code called |
| SQL kept in step | A restated function that copies an earlier one and drifts from it; a view and a function that compute the same thing | `diff`'s restated-function diff; `search` the migrations for the same expression |

Report a structural finding only when it costs something real: the next change will need edits in two places, a reader will misread a name, a dependency will pull in more than it needs. Taste alone is not a finding.

## Bring in your own skills

You probably have skills for this beyond nit. Look at the skills available to you and apply the ones that fit the files the change touches, after nit's own pass:

- A structure or refactoring skill for hidden links, needless links and surplus code.
- A framework's skill for its files (for example one for React components and their data loading).
- The project's own skills (a `node` skill for server code, a `postgres` skill for migrations), and the guidelines in AGENTS.md or CLAUDE.md.

Use them as a checklist against the diff, not as a reason to review the whole repository. Name the skill each finding comes from, so the author can read the rule.

## Example findings

```markdown
3. `src/modules/production/production.service.ts:414` [structure] `getJobCosts` now
   wraps `.rpc("job_wip_balance")` and nothing else; its 6 callers could call the function
   directly, or the wrapper should carry the mapping they each repeat (`?? 0`).
4. `migrations/20250610120000_job-costing.sql:97` [structure]
   `complete_job` copies 80 lines of the earlier definition to change 2; the rest will drift
   from `20250402110000_job-ops.sql` silently. Fine for a migration, but say so in the PR.
5. `src/routes/jobs/$jobId.costs.tsx:31` [structure (react skill:
   parallel loading)] the loader awaits `getJobCosts` and then `getJob`, which don't depend on
   each other: `Promise.all` them.
6. `src/modules/production/utils.ts` [structure (refactoring skill: dead code)]
   `formatCost` lost its only caller with `calculateJobCost`; delete it too.
```
