// crates/luna-js2rs/tests/emitted/src/bundle/main.ts
import { component, f64, system } from "luna";

// crates/luna-js2rs/tests/emitted/src/bundle/lib/math.ts
var count = 2;
var LIMIT = 100;
function scale(x) {
  return x * count;
}

// crates/luna-js2rs/tests/emitted/src/bundle/main.ts
var count2 = 3;
var P = component("t.bundle::P", { x: f64, y: f64 });
function clamp(v) {
  return v > LIMIT ? LIMIT : v;
}
function load() {
  system({
    name: "t.bundle.step",
    query: { write: [P] },
    run(chunk) {
      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, clamp(scale(p.x(i)) + count2 + 4 /* Run */));
      }
    }
  });
}
export {
  P,
  load
};
//# sourceMappingURL=main.js.map
