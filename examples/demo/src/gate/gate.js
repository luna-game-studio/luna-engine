import { component, f32, system } from "luna";
const P = component("gate::P", { x: f32, y: f32, z: f32 });
const V = component("gate::V", { x: f32, y: f32, z: f32 });
export function load() {
  system({ name: "gate.integrate", query: { read: [V], write: [P] }, run(chunk) {
    const p = chunk.write(P), v = chunk.read(V), dt = 0.016;
    for (let i = 0; i < chunk.len; i++) {
      p.setX(i, p.x(i) + v.x(i) * dt);
      p.setY(i, p.y(i) + v.y(i) * dt);
      p.setZ(i, p.z(i) + v.z(i) * dt);
    }
  }});
}
