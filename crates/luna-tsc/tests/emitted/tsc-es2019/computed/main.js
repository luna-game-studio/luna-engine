// TypeScript enums luna has no constants for, read from another file: one with a computed
// member and one with a string member.
import { component, f64, system } from "luna";
import { Computed, Text } from "./mode";
export const A = component("t.computed::A", { x: f64 });
export function load() {
    system({
        name: "t.computed.step",
        stage: "fixed",
        query: { write: [A] },
        run(chunk) {
            const a = chunk.write(A);
            for (let i = 0; i < chunk.len; i++)
                a.setX(i, a.x(i) + Computed.B);
        },
    });
    system({
        name: "t.computed.text",
        stage: "fixed",
        query: { write: [A] },
        run(chunk) {
            const a = chunk.write(A);
            for (let i = 0; i < chunk.len; i++)
                a.setX(i, a.x(i) + Text.B);
        },
    });
}
//# sourceMappingURL=main.js.map