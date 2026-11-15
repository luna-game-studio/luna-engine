// A module whose system refuses a negative number, to see where its fault is reported.
import { component, f64, system } from "luna";
export const A = component("t.js.fault::A", { x: f64 });
export function load() {
    system({
        name: "t.js.fault.check",
        stage: "fixed",
        query: { read: [A] },
        run(chunk) {
            const a = chunk.read(A);
            for (let i = 0; i < chunk.len; i++) {
                const x = a.x(i);
                if (x < 0) {
                    throw new RangeError(`row ${i} holds ${x}`);
                }
            }
        },
    });
}
//# sourceMappingURL=main.js.map