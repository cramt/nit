# Sorting a checks answer: a worked example

```text
3 failed, 1 running, 5 passed, 0 other.

Failed: Test: 1 failed
  src/modules/production/production.service.test.ts:88 [failure] getJobCosts > sums labour and material: expected 140 to be 120
      - Expected  + Received
      - 120
      + 140
  log: gh run view --log-failed --job 41822731

Failed: Lint: 1 error
  src/modules/sales/quote.ts:212 [failure] no-floating-promises: Promises must be awaited
  log: gh run view --log-failed --job 41822740

Failed: Typecheck
  log: gh run view --log-failed --job 41822755

Running: Deploy preview
```

## Test: the test is untouched, the function it calls isn't

The test file isn't in the change. `symbol` on `getJobCosts` at `production.service.test.ts:88` (`show: ["definition"]`) leads to `production.service.ts:412`, and `diff` on that file shows its body changed (it now returns `job_wip_balance`'s number). Caused by the change: the old function summed labour and material, the new one doesn't. Either the function or the test's expectation is wrong; the pull request's description says which was meant.

## Lint: in no changed file

`quote.ts` isn't among the changed files and doesn't call into any of them (`symbol` on the call at `quote.ts:212` leads to `sales/`, which the change doesn't touch). Unrelated: the base likely has it too. Say a rebase onto the current base would show.

## Typecheck: no annotations, so the log

`gh run view --log-failed --job 41822755` prints:

```text
src/modules/production/index.ts(9,10): error TS2305: Module '"./utils"' has no exported member 'calculateJobCost'.
```

`index.ts:9` is not a changed line, but `diff` on `utils.ts` shows `calculateJobCost` removed, and impact lists the re-export as a `removed` use. Caused by the change: drop the re-export, or keep the function.

## Deploy preview: still running

Not read. Say so.

## The report

```markdown
**Caused by the change**
- Test: `production.service.test.ts:88` expected 120, got 140 — `getJobCosts` (`production.service.ts:414`) now returns the WIP balance, not labour plus material.
- Typecheck: `index.ts:9` TS2305 — `calculateJobCost` was removed from `utils.ts` but is still re-exported.

**Unrelated**
- Lint: `sales/quote.ts:212` no-floating-promises — untouched and calls nothing changed; likely failing on main.

**Not read**
- Deploy preview, still running.
```
