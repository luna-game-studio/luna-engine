// TypeScript enums: one declared in the file that reads it, one it exports, and one imported
// from another file.
import { component, f64, system } from "luna";
import { Mode } from "./mode";
export const A = component("t.enums::A", { x: f64 });
var Local;
(function (Local) {
    Local[Local["Idle"] = 0] = "Idle";
    Local[Local["Run"] = 4] = "Run";
    Local[Local["Back"] = -1] = "Back";
})(Local || (Local = {}));
export var Dir;
(function (Dir) {
    Dir[Dir["Up"] = 1] = "Up";
    Dir[Dir["Down"] = -1] = "Down";
})(Dir || (Dir = {}));
export function load() {
    system({
        name: "t.enums.step",
        stage: "fixed",
        query: { write: [A] },
        run(chunk) {
            const a = chunk.write(A);
            for (let i = 0; i < chunk.len; i++) {
                const m = Mode.Run + Local.Back + Dir.Up;
                a.setX(i, a.x(i) + m);
            }
        },
    });
}
//# sourceMappingURL=main.js.map