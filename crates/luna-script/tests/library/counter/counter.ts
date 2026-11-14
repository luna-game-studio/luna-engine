// The example counter script module (`examples/demo/assets/modules/counter`) with what the
// module-library tests exercise beside it: helpers its systems and capabilities call, a clock
// system in each stage, a parallel system, and functions that run interpreted (one in
// `lib/memory.ts`). `src/lib.rs` is its module library, written by hand as `luna-tsc` emits.

import { capability, channel, component, entity, f64, singleton, system, u32, Status } from "luna";
import type { CapabilityContext, Chunk, Entity } from "luna";

export const Counter = component("example.counter_js::Counter", { value: u32 });
export const Scaled = component("example.counter_js::Scaled", { value: u32 });
export const Gain = component("example.counter_js::Gain", { value: u32 }, { default: { value: 1 } });
export const Clock = component("example.counter_js::Clock", { dt: f64, step: f64, fixedDt: f64, fixedStep: f64 });
export const Edges = component("example.counter_js::Edges", { zero: f64, inf: f64, nan: f64 });
export const Stepped = channel("example.counter_js::Stepped", { counter: entity, value: u32 }, { capacity: 1024 });

// The gains set since the module loaded, in a file of a subdirectory: a cache `load` empties.
import { gains, remember } from "./lib/memory";

export function load(): void {
  const input: Entity = singleton("example.counter_js");
  gains.length = 0;

  system({
    name: "example.counter_js.increment",
    query: { write: [Counter] },
    sends: [Stepped],
    parallel: true,
    run(chunk: Chunk) {
      const c = chunk.write(Counter);
      for (let i = 0; i < chunk.len; i++) {
        const v = c.value(i) + 1;
        c.setValue(i, v);
        chunk.send(Stepped, { counter: chunk.entity(i), value: v });
      }
    },
  });

  system({
    name: "example.counter_js.scale",
    stage: "fixed",
    query: { read: [Counter], writeMarked: [Scaled] },
    reads: [Gain],
    run(chunk: Chunk) {
      const gain = chunk.get(input, Gain)?.value ?? 1;
      const c = chunk.read(Counter), s = chunk.write(Scaled);
      for (let i = 0; i < chunk.len; i++) {
        const v = scaled(chunk.entity(i), c.value(i), gain);
        if (s.value(i) !== v) s.setValue(i, v);
      }
    },
  });

  system({
    name: "example.counter_js.clock",
    query: { write: [Clock] },
    run(chunk: Chunk) {
      const k = chunk.write(Clock);
      for (let i = 0; i < chunk.len; i++) {
        k.setDt(i, chunk.dt);
        k.setStep(i, chunk.step);
      }
    },
  });

  system({
    name: "example.counter_js.fixed_clock",
    stage: "fixed",
    query: { write: [Clock] },
    run(chunk: Chunk) {
      const k = chunk.write(Clock);
      for (let i = 0; i < chunk.len; i++) {
        k.setFixedDt(i, chunk.dt);
        k.setFixedStep(i, chunk.step);
      }
    },
  });

  // Numbers JSON has no text for, captured. `run` is a method, so it has `super`: the object's
  // prototype.
  const zero = -0, inf = -Infinity, nan = NaN;
  system({
    name: "example.counter_js.edges",
    query: { write: [Edges] },
    run(chunk: Chunk) {
      const d = chunk.write(Edges), rows = super.hasOwnProperty ? chunk.len : 0;
      for (let i = 0; i < rows; i++) {
        d.setZero(i, zero);
        d.setInf(i, inf);
        d.setNan(i, nan);
      }
    },
  });

  capability({
    id: "counter_js.spawn", effects: "mutating",
    summary: "Spawns `count` counters starting at 0; returns their entities.",
    args: { count: "integer" },
  }, (cx: CapabilityContext, { count }: { count: number }) => {
    if (!(count >= 1 && count <= 10000)) throw new Status("INVALID", "`count` must be 1 to 10000");
    const entities: Entity[] = [];
    for (let i = 0; i < count; i++) entities.push(spawnCounter(cx));
    return { entities };
  });

  capability({
    id: "counter_js.gain.set", effects: "mutating",
    summary: "Sets the gain on the `example.counter_js` singleton that the scale system multiplies by.",
    args: { gain: "integer" },
  }, (cx: CapabilityContext, { gain }: { gain: number }) => {
    if (!(gain >= 0 && gain <= 0xffffffff)) throw new Status("INVALID", `gain ${gain} is not a u32`);
    remember(gain);
    cx.commands.insert(input, Gain, { value: gain });
    return { gain };
  });

  capability({
    id: "counter_js.gain.get", effects: "read_only",
    summary: "Reads the gain on the `example.counter_js` singleton (1 until it is set).",
  }, (cx: CapabilityContext) => ({ gain: cx.registry.get(input, Gain)?.value ?? 1 }));

  capability({
    id: "counter_js.gains", effects: "read_only",
    summary: "The gains set since the module loaded, oldest first.",
  }, () => ({ gains }));

  capability({
    id: "counter_js.scaled", effects: "read_only",
    summary: "Counter `e`'s value times `gain`, as the scale system computes it.",
    input_schema: { type: "object" },
  }, (cx: CapabilityContext, { e, value, gain }: { e: Entity; value: number; gain: number }) =>
    ({ v: scaled(e, value, gain) }));

  capability({
    id: "counter_js.scaled_sum", effects: "read_only",
    summary: "The sum of `scaled(i, 1, 2)` for `i` from 0 to `n - 1`: `n` calls of `scaled`.",
    args: { n: "integer" },
  }, (cx: CapabilityContext, { n }: { n: number }) => {
    let s = 0;
    for (let i = 0; i < n; i++) s += scaled(i, 1, 2);
    return { s };
  });

  capability({
    id: "counter_js.relayed", effects: "read_only",
    summary: "`relayed(a, b)`: a helper that calls back into the interpreter before it reads `b`.",
    input_schema: { type: "object" },
  }, (cx: CapabilityContext, { a, b }: { a: number; b: number }) => ({ v: relayed(a, b) }));

  capability({
    id: "counter_js.times", effects: "read_only",
    summary: "`times(2)`, where each call makes a `times` that multiplies by its `k`.",
    input_schema: { type: "object" },
  }, (cx: CapabilityContext, { k }: { k: number }) => {
    function times(x: number): number {
      return x * k;
    }
    return { v: times(2) };
  });
}

/** Counter `e`'s value times `gain`; past u32 it faults the module. */
export function scaled(e: Entity, value: number, gain: number): number {
  const v = value * gain;
  if (v > 0xffffffff) throw new RangeError(`counter ${e} times ${gain} overflows u32`);
  return v;
}

/** Spawns a counter at 0; returns its entity. */
function spawnCounter(cx: CapabilityContext): Entity {
  return cx.commands.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]);
}

/** `a + b`, read after `relay(a)` has entered `scaled` with arguments of its own. */
export function relayed(a: number, b: number): number {
  relay(a);
  return a + b;
}

/** Enters `scaled`. The library calls it back through the trampoline. */
function relay(a: number): void {
  scaled(a, 100, 1);
}
