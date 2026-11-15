import { Body } from "example.orbit";
function hash(t) {
  const f = new Float64Array(1), u = new Uint32Array(f.buffer);
  let h = 2166136261;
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
function test_bodies_orbit_the_singleton(t) {
  const [e] = t.invoke("orbit.spawn", { count: 1 }).entities;
  t.fixed(10);
  const b = t.registry.get(e, Body);
  t.assert(b.angle > 0 && b.angle < 1, `angle ${b.angle}`);
  t.assert(Math.abs(Math.hypot(b.x, b.y) - 1) < 0.01, `radius ${b.radius}`);
}
function test_240_fixed_steps_give_the_same_bodies_everywhere(t) {
  t.invoke("orbit.spawn", { count: 64 });
  t.fixed(240);
  t.equal(hash(t), "f6f07fed");
}
export {
  test_240_fixed_steps_give_the_same_bodies_everywhere,
  test_bodies_orbit_the_singleton
};
//# sourceMappingURL=orbit.test.js.map
