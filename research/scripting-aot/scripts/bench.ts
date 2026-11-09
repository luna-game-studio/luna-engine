// The large-scale ECS systems as a luna script module: typed views over the chunk's columns,
// `chunk.get` for reads of other entities, `chunk.send` and `chunk.events` for events. Every
// path (QuickJS-NG, V8, the bytecode translator, the TypeScript translator) runs this file.

import { channel, component, entity, f32, system, u32 } from "luna";
import type { Chunk } from "luna";

export const Pos = component("bench::Pos", { x: f32, y: f32, z: f32 });
export const Vel = component("bench::Vel", { x: f32, y: f32, z: f32 });
export const Health = component("bench::Health", { hp: f32, max: f32, regen: f32 });
export const Cooldown = component("bench::Cooldown", { t: f32, period: f32 });
export const Target = component("bench::Target", { e: entity });
export const Flags = component("bench::Flags", { visible: u32, spare: u32 });
export const Acc = component("bench::Acc", { x: f32, y: f32, z: f32 });
export const Hit = channel("bench::Hit", { e: entity, amount: f32, pad: u32 }, { capacity: 1048576 });

const STEER_GAIN = 2;
const COHESION = 0.5;
const BOUND = 120;
const VIEW_R2 = 3600;
/** Entities 0..8 (generation 1) are the flock's anchors. */
const ANCHORS = 8;
const GEN1 = 4294967296;
/** One entity in this many sends an event per step. */
const EVERY = 10;

/** The anchors' positions, refreshed per chunk: a cache, not state. */
const anchors = new Float64Array(3 * ANCHORS);
/** The event reader's cursor. */
let since = 0;

export function load(): void {
  system({
    name: "bench.integrate",
    query: { write: [Pos], read: [Vel] },
    run(chunk: Chunk) {
      const p = chunk.write(Pos), v = chunk.read(Vel), dt = chunk.dt;
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, p.x(i) + v.x(i) * dt);
        p.setY(i, p.y(i) + v.y(i) * dt);
        p.setZ(i, p.z(i) + v.z(i) * dt);
      }
      return 0;
    },
  });

  system({
    name: "bench.steer",
    query: { read: [Target, Pos], write: [Vel] },
    run(chunk: Chunk) {
      const t = chunk.read(Target), p = chunk.read(Pos), v = chunk.write(Vel);
      const k = STEER_GAIN * chunk.dt;
      for (let i = 0; i < chunk.len; i++) {
        const o = chunk.get(t.e(i), Pos);
        if (o === undefined) continue;
        const dx = o.x - p.x(i), dy = o.y - p.y(i), dz = o.z - p.z(i);
        const s = k / Math.sqrt(dx * dx + dy * dy + dz * dz + 1);
        v.setX(i, v.x(i) + dx * s);
        v.setY(i, v.y(i) + dy * s);
        v.setZ(i, v.z(i) + dz * s);
      }
      return 0;
    },
  });

  system({
    name: "bench.flock",
    query: { read: [Pos], write: [Vel] },
    run(chunk: Chunk) {
      for (let k = 0; k < ANCHORS; k++) {
        const a = chunk.get(k + GEN1, Pos)!;
        anchors[3 * k] = a.x;
        anchors[3 * k + 1] = a.y;
        anchors[3 * k + 2] = a.z;
      }
      const p = chunk.read(Pos), v = chunk.write(Vel);
      const c = COHESION * chunk.dt;
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i), y = p.y(i), z = p.z(i);
        let best = Infinity, bi = 0;
        for (let k = 0; k < ANCHORS; k++) {
          const dx = anchors[3 * k] - x, dy = anchors[3 * k + 1] - y, dz = anchors[3 * k + 2] - z;
          const d2 = dx * dx + dy * dy + dz * dz;
          if (d2 < best) { best = d2; bi = k; }
        }
        v.setX(i, v.x(i) + (anchors[3 * bi] - x) * c);
        v.setY(i, v.y(i) + (anchors[3 * bi + 1] - y) * c);
        v.setZ(i, v.z(i) + (anchors[3 * bi + 2] - z) * c);
      }
      return 0;
    },
  });

  system({
    name: "bench.bounds",
    query: { write: [Pos, Vel] },
    run(chunk: Chunk) {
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
      return 0;
    },
  });

  system({
    name: "bench.cull",
    query: { read: [Pos], write: [Flags] },
    run(chunk: Chunk) {
      const p = chunk.read(Pos), f = chunk.write(Flags);
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i), y = p.y(i), z = p.z(i);
        f.setVisible(i, x * x + y * y + z * z < VIEW_R2 ? 1 : 0);
      }
      return 0;
    },
  });

  system({
    name: "bench.regen",
    query: { write: [Health] },
    run(chunk: Chunk) {
      const h = chunk.write(Health), dt = chunk.dt;
      for (let i = 0; i < chunk.len; i++) {
        const hp = h.hp(i) + h.regen(i) * dt, max = h.max(i);
        h.setHp(i, hp < 0 ? 0 : hp > max ? max : hp);
      }
      return 0;
    },
  });

  system({
    name: "bench.cooldown",
    query: { write: [Cooldown] },
    run(chunk: Chunk) {
      const c = chunk.write(Cooldown), dt = chunk.dt;
      for (let i = 0; i < chunk.len; i++) {
        let t = c.t(i) - dt;
        if (t <= 0) t += c.period(i);
        c.setT(i, t);
      }
      return 0;
    },
  });

  system({
    name: "bench.count",
    query: { read: [Health, Flags] },
    run(chunk: Chunk) {
      const h = chunk.read(Health), f = chunk.read(Flags);
      let n = 0;
      for (let i = 0; i < chunk.len; i++) {
        if (f.visible(i) !== 0 && h.hp(i) < 0.5 * h.max(i)) n++;
      }
      return n;
    },
  });

  system({
    name: "bench.random",
    query: { read: [Target], write: [Acc] },
    run(chunk: Chunk) {
      const t = chunk.read(Target), a = chunk.write(Acc);
      for (let i = 0; i < chunk.len; i++) {
        const o = chunk.get(t.e(i), Pos);
        if (o === undefined) continue;
        a.setX(i, a.x(i) + o.x);
        a.setY(i, a.y(i) + o.y);
        a.setZ(i, a.z(i) + o.z);
      }
      return 0;
    },
  });

  system({
    name: "bench.send",
    query: { read: [Health] },
    sends: [Hit],
    run(chunk: Chunk) {
      const h = chunk.read(Health), step = chunk.step;
      for (let i = 0; i < chunk.len; i++) {
        const e = chunk.entity(i);
        if (((e % GEN1) + step) % EVERY === 0) chunk.send(Hit, { e, amount: h.hp(i) });
      }
      return 0;
    },
  });

  system({
    name: "bench.read",
    readsEvents: [Hit],
    run(chunk: Chunk) {
      const ev = chunk.events(Hit, since);
      let sum = 0;
      for (let i = 0; i < ev.len; i++) sum += ev.amount(i);
      since = ev.next;
      return sum;
    },
  });
}
