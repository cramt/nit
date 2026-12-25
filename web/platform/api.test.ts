import { expect, test } from "bun:test";

// api.ts reads the page's address as it loads.
Object.assign(globalThis, { location: { pathname: "/" } });
const { linesOf } = await import("./api");

const streamOf = (chunks: string[]) =>
  new ReadableStream<Uint8Array<ArrayBuffer>>({
    start(controller) {
      for (const c of chunks) controller.enqueue(new TextEncoder().encode(c));
      controller.close();
    },
  });

test("a stream's lines come whole, however its pieces fall", async () => {
  const lines: string[] = [];
  for await (const line of linesOf(streamOf(['{"start":"a"}\n{"do', 'ne":"a"}\n{"review":', "{", '"patch":"x"}}\n'])))
    lines.push(line);
  expect(lines).toEqual(['{"start":"a"}', '{"done":"a"}', '{"review":{"patch":"x"}}']);
});
