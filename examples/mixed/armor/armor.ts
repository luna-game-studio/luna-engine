// The TypeScript part of `game.armor`: the gameplay. The Rust part (`src/`) gives it the
// `Armor` component and the function `mitigate`, imported from "game.armor/rust"; it calls
// `absorbed` back.

import { capability, component, f32, system, Status } from "luna";
import type { CapabilityContext, Chunk, Entity } from "luna";
import { Armor, mitigate } from "game.armor/rust";

/** An entity's health; never below zero. */
export const Health = component("game.armor::Health", { current: f32 });
/** The damage an entity takes at the next update, before its armor; 0 once taken. */
export const Hit = component("game.armor::Hit", { amount: f32 });

/** The share of a hit armor of `reduction` takes off: at most 0.9. The Rust part's `mitigate`
 *  calls it, so the tuning stays with the gameplay. */
export function absorbed(reduction: number): number {
  return Math.min(Math.max(reduction, 0), 0.9);
}

export function load(): void {
  system({
    name: "game.armor.damage",
    query: { read: [Armor], write: [Health, Hit] },
    run(chunk: Chunk) {
      const armor = chunk.read(Armor), health = chunk.write(Health), hit = chunk.write(Hit);
      for (let i = 0; i < chunk.len; i++) {
        const amount = hit.amount(i);
        if (amount === 0) continue;
        const taken = mitigate({ reduction: armor.reduction(i) }, amount);
        health.setCurrent(i, Math.max(0, health.current(i) - taken));
        hit.setAmount(i, 0);
      }
    },
  });

  capability({
    id: "armor.mitigate", effects: "read_only",
    summary: "The damage a hit of `amount` does through `entity`'s armor.",
    args: { entity: "entity", amount: "number" },
  }, (cx: CapabilityContext, { entity, amount }: { entity: Entity; amount: number }) => {
    const armor = cx.registry.get(entity, Armor);
    if (!armor) throw new Status("NOT_FOUND", `entity ${entity} has no armor`);
    return { taken: mitigate(armor, amount) };
  });
}
