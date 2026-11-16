import { component, f64, system } from "luna";
import { Mode } from "./mode";
const A = component("t.enums::A", { x: f64 });
var Local = /* @__PURE__ */ ((Local2) => {
  Local2[Local2["Idle"] = 0] = "Idle";
  Local2[Local2["Run"] = 4] = "Run";
  Local2[Local2["Back"] = -1] = "Back";
  return Local2;
})(Local || {});
var Dir = /* @__PURE__ */ ((Dir2) => {
  Dir2[Dir2["Up"] = 1] = "Up";
  Dir2[Dir2["Down"] = -1] = "Down";
  return Dir2;
})(Dir || {});
function load() {
  system({
    name: "t.enums.step",
    stage: "fixed",
    query: { write: [A] },
    run(chunk) {
      const a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) {
        const m = Mode.Run + -1 /* Back */ + 1 /* Up */;
        a.setX(i, a.x(i) + m);
      }
    }
  });
}
export {
  A,
  Dir,
  load
};
//# sourceMappingURL=main.js.map
