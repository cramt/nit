const fs = require("fs");
import def, { named as alias } from "./mod.js";

export function* walk(dir) {
  for (const f of fs.readdirSync(dir)) yield f;
}

class Queue extends Array {
  #secret = 1;
  static create() {
    return new Queue();
  }
  get size() {
    return this.length + this.#secret;
  }
}

const handlers = {
  onOpen() {},
  onClose: function () {},
  onError: (e) => console.error(e, alias.name),
};

var legacy = function named() {};
let counter = 0;

suite("js suite", function () {
  bench("fast", () => {});
});

export default def;
