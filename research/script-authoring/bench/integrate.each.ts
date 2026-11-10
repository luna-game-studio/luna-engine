// The integrate system in the sketch: a per-entity callback, desugared to the chunk loop.
import { module, f32 } from "luna";

const DT = 0.016;
const m = module("t.gate");
const P = m.component("P", { x: f32, y: f32, z: f32 });
const V = m.component("V", { x: f32, y: f32, z: f32 });

m.system("integrate").write(P).read(V).each((p, v) => {
  p.x += v.x * DT;
  p.y += v.y * DT;
  p.z += v.z * DT;
});
