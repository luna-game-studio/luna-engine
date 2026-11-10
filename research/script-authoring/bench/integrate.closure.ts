// The integrate system with `each` done at run time (`rows.ts`).
import { component, f32 } from "luna";
import { each } from "./rows";

const DT = 0.016;
const P = component("t.gate::P", { x: f32, y: f32, z: f32 });
const V = component("t.gate::V", { x: f32, y: f32, z: f32 });

export function load() {
  const xyz = ["x", "y", "z"];
  each({ name: "t.gate.integrate", query: { write: [P], read: [V] } },
    [[P, true, xyz], [V, false, xyz]], (p, v) => {
      p.x += v.x * DT;
      p.y += v.y * DT;
      p.z += v.z * DT;
    });
}
