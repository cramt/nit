import { helper } from "./a";

export function sum(a, b) {
  return a + b;
}

export const total = sum(
  helper(1),
  helper(2)
);
