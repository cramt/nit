export function helper(x: number) { // @def imported @exported helper
  return x + 1;
}

export function other() { // @def alias
  return 2;
}

export function deep() { // @def reexport
  return 3;
}

function hidden() { // @private hidden
  return 4;
}

export class Box { // @exported Box
  open() { // @def method
    return hidden();
  }
}
