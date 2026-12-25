import fallback, * as path from "node:path";
import { readFile as read, type Stats } from "node:fs";
export * from "./all";
export * as group from "./group";
export { a as b, c } from "./named";

export interface Config {
  token?: string;
}
export type Id = string | number;
export enum Mode {
  Fast,
  Slow,
}
export const LIMIT = 10;
const café = "日本😀"; const after = café.length;

export function resolveToken(cfg: Config): string {
  return cfg.token ?? path.join("a", fallback(cfg));
}

export class Client<T> {
  private count = 0;
  constructor(readonly base: string) {}
  async get(url: string): Promise<T> {
    return (await read(url)) as T;
  }
  static of = (base: string) => new Client(base);
}

namespace Inner {
  export const helper = () => 1;
}

describe("a suite", () => {
  it(`names "tests" by their string`, () => {});
  test.each([1])("skipped %i", () => {});
});

export { LIMIT as limit };
export default resolveToken;
