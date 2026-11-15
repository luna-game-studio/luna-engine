// Tests of the example orbit script module, run on every backend by
// `luna_script::testing::check_script_module` and in the browser smoke. The known hash after
// 240 fixed steps is the same on QuickJS-NG, compiled and in the browser, natively and in the
// web build.
import { Body } from "example.orbit";
/** FNV-1a over the bits of every body's fields, in query order. */
function hash(t) {
    const f = new Float64Array(1), u = new Uint32Array(f.buffer);
    let h = 0x811c9dc5;
    for (const e of t.registry.query(Body)) {
        const b = t.registry.get(e, Body);
        for (const v of [b.angle, b.radius, b.speed, b.x, b.y, b.energy]) {
            f[0] = v;
            h = Math.imul(h ^ u[0], 16777619) >>> 0;
            h = Math.imul(h ^ u[1], 16777619) >>> 0;
        }
    }
    return h.toString(16);
}
export function test_bodies_orbit_the_singleton(t) {
    const [e] = t.invoke("orbit.spawn", { count: 1 }).entities;
    t.fixed(10);
    const b = t.registry.get(e, Body);
    t.assert(b.angle > 0 && b.angle < 1, `angle ${b.angle}`);
    t.assert(Math.abs(Math.hypot(b.x, b.y) - 1) < 0.01, `radius ${b.radius}`);
}
export function test_240_fixed_steps_give_the_same_bodies_everywhere(t) {
    t.invoke("orbit.spawn", { count: 64 });
    t.fixed(240);
    t.equal(hash(t), "f6f07fed");
}
//# sourceMappingURL=orbit.test.js.map