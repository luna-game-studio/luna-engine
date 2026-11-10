// What the editor rejects in the sketch: each `@ts-expect-error` line must be a type error, so
// `tsc` fails if the sketch's types stop catching it.
import { module, f32, u32 } from "luna";

const m = module("t.errors");
const P = m.component("P", { x: f32, y: f32 });
const V = m.component("V", { x: f32, y: f32 });
const Gain = m.component("Gain", { value: u32 });

m.system("integrate").write(P).read(V).single(Gain).each((p, v, gain, it) => {
  p.x += v.x * it.dt * gain.value;
  // @ts-expect-error a read term's fields are read-only
  v.x = 0;
  // @ts-expect-error a single term is read-only
  gain.value = 2;
  // @ts-expect-error `P` has no field `z`
  p.z = 1;
  // @ts-expect-error a field holds a number
  p.y = "up";
});

// @ts-expect-error a row per term and then `it`: five parameters for three terms
m.system("too_many").write(P).read(V).single(Gain).each((p, v, gain, it, extra) => {});

m.capability("spawn", { effects: "mutating", args: { count: "integer" } }, (cx, { count }) => {
  // @ts-expect-error `count` is a number
  count.toUpperCase();
});
