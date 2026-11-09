// The scripting guide's example module `game.spin`: every fixed step, entities with a `Spin`
// turn about their Y axis. The module-authoring guide writes the same module in Rust and as a
// hot module.
//
// The module keeps nothing between calls: speeds and rotations live in the World.

import { component, f32, system } from "luna";
import type { Chunk } from "luna";
import { Transform } from "luna.scene";

/** Radians per second about the entity's Y axis. */
export const Spin = component("game.spin::Spin", { speed: f32 });

export function load(): void {
  system({
    name: "game.spin.rotate", stage: "fixed", labels: ["game.spin.rotate"],
    query: { read: [Spin], writeMarked: [Transform] },
    parallel: true,
    run(chunk: Chunk) {
      const s = chunk.read(Spin), t = chunk.write(Transform);
      for (let i = 0; i < chunk.len; i++) {
        const speed = s.speed(i);
        // A row whose setter does not run stays unmarked, so a spin of 0 wakes no change log.
        if (speed === 0) continue;
        const half = speed * chunk.dt * 0.5, sin = Math.sin(half), cos = Math.cos(half);
        const x = t.rotation(i, 0), y = t.rotation(i, 1), z = t.rotation(i, 2), w = t.rotation(i, 3);
        t.setRotation(i, 0, x * cos - z * sin);
        t.setRotation(i, 1, y * cos + w * sin);
        t.setRotation(i, 2, z * cos + x * sin);
        t.setRotation(i, 3, w * cos - y * sin);
      }
    },
  });
}
