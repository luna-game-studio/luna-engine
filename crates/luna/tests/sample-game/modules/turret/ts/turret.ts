import { component, f32, system } from "luna";
import type { Chunk } from "luna";
import { Health } from "game.combat";
import { Regen } from "game.regen";

/** A turret's damage per step. */
export const Turret = component("game.turret::Turret", { damage: f32 });

export function load(): void {
  system({
    name: "game.turret.fire",
    stage: "fixed",
    query: { read: [Turret, Regen], write: [Health] },
    run(chunk: Chunk) {
      const turret = chunk.read(Turret), regen = chunk.read(Regen), health = chunk.write(Health);
      for (let i = 0; i < chunk.len; i++) {
        const lost: number = turret.damage(i) - regen.per_second(i);
        health.setCurrent(i, health.current(i) - lost);
      }
    },
  });
}
