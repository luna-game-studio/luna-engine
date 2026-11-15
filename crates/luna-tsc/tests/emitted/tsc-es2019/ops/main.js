// Optional chaining and nullish coalescing, which tools write out for targets below ES2020.
import { component, f64, singleton, system, u32 } from "luna";
const P = component("t.ops::P", { x: f64, y: f64 });
const G = component("t.ops::G", { value: u32 });
export function load() {
    const input = singleton("t.ops");
    system({
        name: "t.ops.step",
        query: { write: [P] },
        reads: [G],
        run(chunk) {
            var _a;
            var _b;
            const p = chunk.write(P);
            const gain = (_b = (_a = chunk.get(input, G)) === null || _a === void 0 ? void 0 : _a.value) !== null && _b !== void 0 ? _b : 1;
            const g = chunk.get(input, G);
            const v = g === null || g === void 0 ? void 0 : g.value;
            const w = v !== null && v !== void 0 ? v : 2;
            for (let i = 0; i < chunk.len; i++)
                p.setX(i, p.x(i) * gain + w);
        },
    });
}
//# sourceMappingURL=main.js.map