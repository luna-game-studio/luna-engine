// The frame of eight systems in the sketch. The flock reads its anchors once per chunk before
// its loop, which a per-entity callback cannot express, so it is today's chunk callback
// (`chunks`), the same code as in `frame.hand.ts`.
import { module, entity, f32, u32 } from "luna";

const DT = Math.fround(1 / 60);
const STEER = Math.fround(2 * DT), COHESION = Math.fround(0.5 * DT), BOUND = 120, VIEW_R2 = 3600;
const m = module("t.frame");
const Pos = m.component("Pos", { x: f32, y: f32, z: f32 });
const Vel = m.component("Vel", { x: f32, y: f32, z: f32 });
const Health = m.component("Health", { hp: f32, max: f32, regen: f32 });
const Cooldown = m.component("Cooldown", { t: f32, period: f32 });
const Target = m.component("Target", { e: entity });
const Flags = m.component("Flags", { visible: u32, spare: u32 });
const Anchors = m.component("Anchors", { a0: entity, a1: entity, a2: entity,
  a3: entity, a4: entity, a5: entity, a6: entity, a7: entity });
let counted = 0;

m.system("steer").read(Target).read(Pos).write(Vel).each((t, p, v, it) => {
  const o = it.get(t.e, Pos);
  if (o === undefined) return;
  const dx = o.x - p.x, dy = o.y - p.y, dz = o.z - p.z;
  const s = STEER / Math.sqrt(dx * dx + dy * dy + dz * dz + 1);
  v.x += dx * s;
  v.y += dy * s;
  v.z += dz * s;
});

m.system("flock").after("t.frame.steer").read(Pos).write(Vel).reads(Anchors, Pos).chunks((chunk) => {
  const a = chunk.get(m.singleton, Anchors), ax = new Float32Array(24);
  const ids = [a.a0, a.a1, a.a2, a.a3, a.a4, a.a5, a.a6, a.a7];
  for (let k = 0; k < 8; k++) {
    const q = chunk.get(ids[k], Pos);
    ax[3 * k] = q.x; ax[3 * k + 1] = q.y; ax[3 * k + 2] = q.z;
  }
  const p = chunk.read(Pos), v = chunk.write(Vel);
  for (let i = 0; i < chunk.len; i++) {
    const x = p.x(i), y = p.y(i), z = p.z(i);
    let best = Infinity, bi = 0;
    for (let k = 0; k < 8; k++) {
      const dx = ax[3 * k] - x, dy = ax[3 * k + 1] - y, dz = ax[3 * k + 2] - z;
      const d2 = dx * dx + dy * dy + dz * dz;
      if (d2 < best) { best = d2; bi = k; }
    }
    v.setX(i, v.x(i) + (ax[3 * bi] - x) * COHESION);
    v.setY(i, v.y(i) + (ax[3 * bi + 1] - y) * COHESION);
    v.setZ(i, v.z(i) + (ax[3 * bi + 2] - z) * COHESION);
  }
});

m.system("move").after("t.frame.flock").write(Pos).read(Vel).each((p, v) => {
  p.x += v.x * DT;
  p.y += v.y * DT;
  p.z += v.z * DT;
});

m.system("bounds").after("t.frame.move").write(Pos).write(Vel).each((p, v) => {
  const x = p.x, y = p.y, z = p.z;
  if (x > BOUND) { p.x = BOUND; v.x = -v.x; }
  else if (x < -BOUND) { p.x = -BOUND; v.x = -v.x; }
  if (y > BOUND) { p.y = BOUND; v.y = -v.y; }
  else if (y < -BOUND) { p.y = -BOUND; v.y = -v.y; }
  if (z > BOUND) { p.z = BOUND; v.z = -v.z; }
  else if (z < -BOUND) { p.z = -BOUND; v.z = -v.z; }
});

m.system("cull").after("t.frame.bounds").read(Pos).write(Flags).each((p, f) => {
  const x = p.x, y = p.y, z = p.z;
  f.visible = x * x + y * y + z * z < VIEW_R2 ? 1 : 0;
});

m.system("regen").write(Health).each((h) => {
  const hp = h.hp + h.regen * DT, max = h.max;
  h.hp = hp < 0 ? 0 : hp > max ? max : hp;
});

m.system("cooldown").write(Cooldown).each((c) => {
  let t = c.t - DT;
  if (t <= 0) t += c.period;
  c.t = t;
});

m.system("count").after("t.frame.cull", "t.frame.regen").read(Health).read(Flags).each((h, f) => {
  if (f.visible !== 0 && h.hp < 0.5 * h.max) counted++;
});
