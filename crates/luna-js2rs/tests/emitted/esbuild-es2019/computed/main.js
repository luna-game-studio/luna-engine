import { component, f64, system } from "luna";
import { Computed, Text } from "./mode";
const A = component("t.computed::A", { x: f64 });
function load() {
  system({
    name: "t.computed.step",
    stage: "fixed",
    query: { write: [A] },
    run(chunk) {
      const a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) a.setX(i, a.x(i) + Computed.B);
    }
  });
  system({
    name: "t.computed.text",
    stage: "fixed",
    query: { write: [A] },
    run(chunk) {
      const a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) a.setX(i, a.x(i) + Text.B);
    }
  });
}
export {
  A,
  load
};
//# sourceMappingURL=main.js.map
