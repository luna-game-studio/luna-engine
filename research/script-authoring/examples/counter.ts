// The example counter script module in the sketch (today: crates/luna-demo/assets/modules/counter).
import { module, entity, u32, Status } from "luna";
import type { Entity } from "luna";

const m = module("example.counter_js");

/** A counter the increment system adds 1 to every update. */
export const Counter = m.component("Counter", { value: u32 });
/** The counter times the gain, kept by the fixed-step scale system, marked only when it changes. */
export const Scaled = m.component("Scaled", { value: u32 });
/** The factor the scale system multiplies by, on the module's singleton; 1 by default. */
export const Gain = m.component("Gain", { value: u32 }, { default: { value: 1 } });
/** Sent for every counter the increment system steps, with its new value. */
export const Stepped = m.channel("Stepped", { counter: entity, value: u32 }, { capacity: 1024 });

m.system("increment").write(Counter).each((c, it) => {
  c.value += 1;
  it.send(Stepped, { counter: it.entity, value: c.value });
});

m.system("scale").fixed().read(Counter).writeMarked(Scaled).single(Gain).each((c, s, gain, it) => {
  const v = c.value * gain.value;
  if (v > 0xffffffff) throw new RangeError(`counter ${it.entity} times ${gain.value} overflows u32`);
  if (s.value !== v) s.value = v;
});

/** Spawns `count` counters starting at 0; returns their entities. */
m.capability("spawn", {
  effects: "mutating", args: { count: "integer" },
  examples: [{ args: { count: 2 }, note: "spawn two counters" }],
}, (cx, { count }) => {
  if (!(count >= 1 && count <= 10000)) throw new Status("INVALID", "`count` must be 1 to 10000");
  const entities: Entity[] = [];
  for (let i = 0; i < count; i++) {
    entities.push(cx.commands.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]));
  }
  return { entities };
});

/** Sets the gain on the `example.counter_js` singleton that the scale system multiplies by. */
m.capability("gain.set", {
  effects: "mutating", args: { gain: "integer" },
  examples: [{ args: { gain: 3 }, note: "triple the scaled values" }],
}, (cx, { gain }) => {
  cx.commands.insert(m.singleton, Gain, { value: gain });
  return { gain };
});

/** Reads the gain on the `example.counter_js` singleton (1 until it is set). */
m.capability("gain.get", {
  effects: "read_only", examples: [{ args: {}, note: "read the gain" }],
}, (cx) => ({ gain: cx.world.get(m.singleton, Gain)?.value ?? 1 }));
