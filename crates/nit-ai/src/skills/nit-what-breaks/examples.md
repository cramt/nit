# Settling impact rows: worked examples

One `impact` answer, and the calls that settle each row. Paths are shortened to their last folders.

```text
Dated before main's newest: migrations/20250610120000_job-costing.sql sorts before 20250612093000_add-shelf-life.sql, so what runs the folder in name order (migrations) runs it out of order, or never where 20250612093000_add-shelf-life.sql already ran. Give it a later date.

name,kind,at,uses,files,change,note
loader,function,routes/x+/job+/$jobId.costs.tsx:18,17,17,returns,by-name
run,method,jobs/Scheduler.ts:64,4,3,signature,by-name
getJobCosts,function,production/production.service.ts:412,6,4,returns,exact
complete_job,function,migrations/20250610120000_job-costing.sql:97,3,3,,by-string
calculateJobCost,function,production/utils.ts:88,2,2,,removed
requirePermissions,function,auth/permissions.server.ts:30,252,118,throws,by-name
```

The first line is a finding before any row: rename the migration to a date after `20250612093000`.

## by-name: a route's `loader`

```text
loader:
routes/x+/item+/$itemId.tsx:40  const { item } = useLoaderData<typeof loader>();
routes/x+/job+/$jobId.tsx:52  const { job } = useLoaderData<typeof loader>();
(…15 more, shortened here)
```

Every route declares a `loader`. Ask where one of these leads:

`symbol` with `{"name": "loader", "at": "routes/x+/item+/$itemId.tsx:40", "show": ["definition"]}`

```text
routes/x+/item+/$itemId.tsx:21
  export async function loader({ request, params }: LoaderFunctionArgs) {
    const { client } = await requirePermissions(request, { view: "parts" });
```

Its own file's `loader`, not the changed one. A few of these and the pattern is clear: report "loader: by-name, 0 of 17 uses reach the change". If one does lead to `$jobId.costs.tsx:18`, that use is a real dependent: read it.

## by-name: a method `run` on another object

```text
run:
jobs/nightly.ts:27  await queue.run(batch);
jobs/Scheduler.test.ts:12  scheduler.run();
```

`queue` is a `JobQueue`, which has a `run` of its own: `symbol` with `show: ["definition"]` at `jobs/nightly.ts:27` leads to `jobs/JobQueue.ts`, not `Scheduler.ts`, so drop it. `scheduler.run()` in the test does reach the changed method: check it still passes. (A bare `run()` in a file that imports another `run` is already left out of the row.)

## by-string: a SQL function

```text
complete_job:
migrations/20250402110000_job-ops.sql:77  PERFORM complete_job(NEW.job_id, NEW.quantity);
production/production.service.ts:530  .rpc("complete_job", { job_id: jobId, quantity })
lib/analytics.ts:18  track("complete_job");
```

- The trigger at `job-ops.sql:77` calls it with two arguments. If the new definition takes three, the trigger fails at run time, not at migration time. Unless a later migration restates that trigger (then the later one is listed instead).
- `.rpc("complete_job", {...})` passes named arguments: check the names match the new parameters (`p_job_id` vs `job_id` is a break).
- `track("complete_job")` is an event name. Drop it.

To see what changed in the function itself, `diff` on the migration diffs it against the definition it replaces.

## removed

```text
calculateJobCost:
purchasing/purchasing.service.ts:205  const cost = calculateJobCost(lines);
production/index.ts:9  export { calculateJobCost } from "./utils";
```

Both break: the call at 205 has nothing to call, and the re-export fails the build. Check the change didn't add a `calculateJobCost` elsewhere first (`symbol` with `{"name": "calculateJobCost"}`).

## exact, and an import line on its own

```text
getJobCosts:
api+/job.$id.export.ts:44  const costs = await getJobCosts(client, params.id);
ui/Jobs/JobCosts.tsx:3  import { getJobCosts } from "~/modules/production";
```

`exact`: trust the list. `JobCosts.tsx` shows only its import, so it has no other use in lines the change left alone. Read it: the change may have rewritten its call (then it's in the diff), or it passes `getJobCosts` along as a value (then follow that).

## callers while the server loads

```text
The language server is still loading the project, so here are getJobCosts's uses by nit's reading (symbol's uses): the calls are among them.
Elsewhere:
api+/job.$id.export.ts:44  const costs = await getJobCosts(client, params.id);
…
TypeScript server is loading this project for the agent, so this is nit's own reading: types and exact callers once it has loaded. Ask again.
```

Use it to start reading, then ask `symbol` with `show: ["callers"]` again: the exact answer names the calling functions with their first lines.

## symbol's uses

```text
Touched by this change:
production/production.service.ts:412*  export async function getJobCosts(client: Client, jobId: string) {
Elsewhere:
api+/job.$id.export.ts:44  const costs = await getJobCosts(client, params.id);
```

`*` marks a line the change touches. Comments and strings are left out; "Same text, not checked to be the same thing" lists lines nit couldn't tie to a declaration.

## throws: a changed Response body

A one-line change: the 429 `requirePermissions` throws now has a JSON body instead of text. Its 252 uses call it; none of them is what breaks. The row says so and lists what reads the value instead:

```text
requirePermissions changed what it throws, returns or writes (throws): what reads it, not its 252 uses, is what can break:
status 429 (2 lines):
api/client/retry.ts:14  if (res.status === 429) return retryAfter(res);
docs/openapi/v1.yaml:212  "429":
a thrown Response (1 line):
server/handle.ts:41  if (error instanceof Response) return error;
"Rate limit exceeded" (1 line):
test/limits.test.ts:9  expect(await res.text()).toBe("Rate limit exceeded");
text/plain (1 line):
docs/openapi/v1.yaml:216  text/plain:
```

Read each: `docs/openapi/v1.yaml` still declares the 429 as `text/plain` and the test reads the body as text. Both are findings: the spec and the test say what clients were promised. The `instanceof Response` catch passes the Response on unchanged: it holds.

