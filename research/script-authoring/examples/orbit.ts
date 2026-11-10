// The example orbit script module in the sketch (today: crates/luna-script/examples/orbit).
import { module, f64, Status } from "luna";
import type { Entity } from "luna";

const m = module("example.orbit");

/** A body orbiting the module's singleton. */
export const Body = m.component("Body", {
  angle: f64, radius: f64, speed: f64, x: f64, y: f64, energy: f64,
});

m.system("step").fixed().write(Body).each((b, it) => {
  const r = b.radius;
  const a = b.angle + (b.speed / Math.pow(r, 1.5)) * it.dt;
  const x = r * Math.cos(a), y = r * Math.sin(a);
  b.angle = Math.atan2(y, x);
  b.x = x;
  b.y = y;
  b.radius = Math.hypot(x, y) * (1 + 0.001 * Math.sin(3 * a));
  const e = b.energy * Math.exp(-0.01 * it.dt);
  b.energy = e + Math.log1p(Math.abs(Math.tanh(x))) * 0.01 + Math.cbrt(y) * 0.001;
});

/** Spawns `count` bodies orbiting the `example.orbit` singleton; returns their entities. */
m.capability("spawn", {
  effects: "mutating", args: { count: "integer" },
  examples: [{ args: { count: 8 }, note: "spawn eight bodies" }],
}, (cx, { count }) => {
  if (!(count >= 1 && count <= 10000)) throw new Status("INVALID", "`count` must be 1 to 10000");
  const entities: Entity[] = [];
  for (let i = 0; i < count; i++) {
    const e = cx.commands.spawn([[Body, {
      angle: i * 0.37, radius: 1 + i * 0.05, speed: 0.5 + (i % 7) * 0.1, energy: 1,
    }]]);
    cx.commands.attach(e, m.singleton);
    entities.push(e);
  }
  return { entities };
});
