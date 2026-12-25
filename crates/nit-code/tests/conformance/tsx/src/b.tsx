import { helper, other as renamed, Box } from "./a";
import { deep } from "./re";

export const r1 = helper(1); // @use helper imported
export const r2 = renamed(); // @use renamed alias
export const r3 = deep(); // @use deep reexport

export function f() {
  const helper = 5; // @def shadow
  return helper; // @use helper shadow
}

const box = new Box();
box.open(); // @use open method
