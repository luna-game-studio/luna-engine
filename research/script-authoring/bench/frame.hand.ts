// The large-scale study's frame of eight systems as written today (the engine's gate, serial).
import { component, entity, f32, singleton, system, u32 } from "luna";

const DT = Math.fround(1 / 60);
const STEER = Math.fround(2 * DT), COHESION = Math.fround(0.5 * DT), BOUND = 120, VIEW_R2 = 3600;
const Pos = component("t.frame::Pos", { x: f32, y: f32, z: f32 });
const Vel = component("t.frame::Vel", { x: f32, y: f32, z: f32 });
const Health = component("t.frame::Health", { hp: f32, max: f32, regen: f32 });
const Cooldown = component("t.frame::Cooldown", { t: f32, period: f32 });
const Target = component("t.frame::Target", { e: entity });
const Flags = component("t.frame::Flags", { visible: u32, spare: u32 });
const Anchors = component("t.frame::Anchors", { a0: entity, a1: entity, a2: entity,
  a3: entity, a4: entity, a5: entity, a6: entity, a7: entity });
let counted = 0;

export function load() {
  const anchors = singleton("t.frame");
  system({ name: "t.frame.steer", query: { read: [Target, Pos], write: [Vel] }, reads: [Pos],
    run(chunk) {
      const t = chunk.read(Target), p = chunk.read(Pos), v = chunk.write(Vel);
      for (let i = 0; i < chunk.len; i++) {
        const o = chunk.get(t.e(i), Pos);
        if (o === undefined) continue;
        const dx = o.x - p.x(i), dy = o.y - p.y(i), dz = o.z - p.z(i);
        const s = STEER / Math.sqrt(dx * dx + dy * dy + dz * dz + 1);
        v.setX(i, v.x(i) + dx * s);
        v.setY(i, v.y(i) + dy * s);
        v.setZ(i, v.z(i) + dz * s);
      }
    } });
  system({ name: "t.frame.flock", after: ["t.frame.steer"],
    query: { read: [Pos], write: [Vel] }, reads: [Anchors, Pos], run(chunk) {
      const a = chunk.get(anchors, Anchors), ax = new Float32Array(24);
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
    } });
  system({ name: "t.frame.move", after: ["t.frame.flock"],
    query: { read: [Vel], write: [Pos] }, run(chunk) {
      const p = chunk.write(Pos), v = chunk.read(Vel);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, p.x(i) + v.x(i) * DT);
        p.setY(i, p.y(i) + v.y(i) * DT);
        p.setZ(i, p.z(i) + v.z(i) * DT);
      }
    } });
  system({ name: "t.frame.bounds", after: ["t.frame.move"],
    query: { write: [Pos, Vel] }, run(chunk) {
      const p = chunk.write(Pos), v = chunk.write(Vel);
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i), y = p.y(i), z = p.z(i);
        if (x > BOUND) { p.setX(i, BOUND); v.setX(i, -v.x(i)); }
        else if (x < -BOUND) { p.setX(i, -BOUND); v.setX(i, -v.x(i)); }
        if (y > BOUND) { p.setY(i, BOUND); v.setY(i, -v.y(i)); }
        else if (y < -BOUND) { p.setY(i, -BOUND); v.setY(i, -v.y(i)); }
        if (z > BOUND) { p.setZ(i, BOUND); v.setZ(i, -v.z(i)); }
        else if (z < -BOUND) { p.setZ(i, -BOUND); v.setZ(i, -v.z(i)); }
      }
    } });
  system({ name: "t.frame.cull", after: ["t.frame.bounds"],
    query: { read: [Pos], write: [Flags] }, run(chunk) {
      const p = chunk.read(Pos), f = chunk.write(Flags);
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i), y = p.y(i), z = p.z(i);
        f.setVisible(i, x * x + y * y + z * z < VIEW_R2 ? 1 : 0);
      }
    } });
  system({ name: "t.frame.regen", query: { write: [Health] }, run(chunk) {
    const h = chunk.write(Health);
    for (let i = 0; i < chunk.len; i++) {
      const hp = h.hp(i) + h.regen(i) * DT, max = h.max(i);
      h.setHp(i, hp < 0 ? 0 : hp > max ? max : hp);
    }
  } });
  system({ name: "t.frame.cooldown", query: { write: [Cooldown] }, run(chunk) {
    const c = chunk.write(Cooldown);
    for (let i = 0; i < chunk.len; i++) {
      let t = c.t(i) - DT;
      if (t <= 0) t += c.period(i);
      c.setT(i, t);
    }
  } });
  system({ name: "t.frame.count", after: ["t.frame.cull", "t.frame.regen"],
    query: { read: [Health, Flags] }, run(chunk) {
      const h = chunk.read(Health), f = chunk.read(Flags);
      let k = 0;
      for (let i = 0; i < chunk.len; i++) {
        if (f.visible(i) !== 0 && h.hp(i) < 0.5 * h.max(i)) k++;
      }
      counted += k;
    } });
}
