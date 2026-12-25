import { expect, test } from "bun:test";
import { ConnectionService } from "./connectionService";

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

function setUp(app: string | null = null) {
  const said: boolean[] = [];
  const server = { up: true };
  const state = { updating: null as unknown };
  const opened: string[] = [];
  const connection = new ConnectionService(
    { get: () => state, set: ({ unreachable }) => said.push(unreachable) },
    { ask: async () => server.up, app, open: (url) => opened.push(url), askEveryMs: 5, startWaitMs: 30 },
  );
  let returns = 0;
  connection.onDidReturn(() => returns++);
  return { connection, said, server, state, opened, returns: () => returns };
}

test("a server that is gone is said once, and its return takes that back", async () => {
  const { connection, said, server, returns } = setUp();
  server.up = false;
  connection.lost();
  connection.lost();
  await wait(80);
  expect(said).toEqual([true]);
  server.up = true;
  await wait(40);
  expect(said).toEqual([true, false]);
  expect(returns()).toBe(1);
  // Gone again: said again.
  server.up = false;
  connection.lost();
  await wait(80);
  expect(said).toEqual([true, false, true]);
  connection.dispose();
});

test("one request that failed, or a restart, says nothing", async () => {
  const { connection, said, returns } = setUp();
  connection.lost();
  await wait(40);
  expect(said).toEqual([]);
  expect(returns()).toBe(0);
  connection.dispose();
});

test("nit's own update restarting it says so itself", async () => {
  const { connection, said, server, state } = setUp();
  state.updating = { stage: "restart" };
  server.up = false;
  connection.lost();
  await wait(60);
  expect(said).toEqual([]);
  connection.dispose();
});

test("where nit's app is, start opens it; where there is none, there is nothing to start", () => {
  const app = setUp("nit://start");
  expect(app.connection.canStart).toBe(true);
  app.connection.start();
  expect(app.opened).toEqual(["nit://start"]);
  const none = setUp(null);
  expect(none.connection.canStart).toBe(false);
  none.connection.start();
  expect(none.opened).toEqual([]);
});

test("Start nit says it is starting, says to start it by hand if it doesn't answer, and stops once it does", async () => {
  const { connection, server } = setUp("nit://start");
  const seen: string[] = [];
  connection.onDidChangeStarting(() => seen.push(connection.starting));
  server.up = false;
  connection.lost();
  await wait(40);
  connection.start();
  expect(connection.starting).toBe("starting");
  await wait(60);
  expect(connection.starting).toBe("stuck");
  server.up = true;
  await wait(30);
  expect(connection.starting).toBe("no");
  expect(seen).toEqual(["starting", "stuck", "no"]);
  connection.dispose();
});

test("Start nit pressed again once stuck opens the app again and waits as long again", async () => {
  const { connection, server, opened } = setUp("nit://start");
  server.up = false;
  connection.lost();
  await wait(40);
  connection.start();
  await wait(60);
  expect(connection.starting).toBe("stuck");
  connection.start();
  expect(opened).toEqual(["nit://start", "nit://start"]);
  expect(connection.starting).toBe("starting");
  await wait(15);
  expect(connection.starting).toBe("starting"); // the wait began again
  await wait(45);
  expect(connection.starting).toBe("stuck");
  connection.dispose();
});
