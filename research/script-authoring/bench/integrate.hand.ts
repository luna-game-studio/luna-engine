// The integrate system as written today: a chunk callback over typed views (the engine's gate).
import { component, f32, system } from "luna";

const DT = 0.016;
const P = component("t.gate::P", { x: f32, y: f32, z: f32 });
const V = component("t.gate::V", { x: f32, y: f32, z: f32 });

export function load() {
  system({
    name: "t.gate.integrate", query: { write: [P], read: [V] },
    run(chunk) {
      const p = chunk.write(P), v = chunk.read(V);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, p.x(i) + v.x(i) * DT);
        p.setY(i, p.y(i) + v.y(i) * DT);
        p.setZ(i, p.z(i) + v.z(i) * DT);
      }
    },
  });
}
