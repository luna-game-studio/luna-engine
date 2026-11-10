// `game.combat` in the sketch (today: crates/luna-example-gameplay/scripts/combat): the Rust
// module's contract under the Rust names and its two fixed-step systems, as observers of the
// channels they react to. The runtime keeps each observer's cursor and hands it the records
// sent since its last run, so neither the `FixedTime` query nor the step filter is needed.
import { module, array, entity, f32, u32 } from "luna";
import type { Entity, ValuesOf } from "luna";
import { Tags, TimerFired } from "luna.logic";
import { TriggerEvent } from "luna.physics";

const m = module("game.combat");

export const Health = m.component("luna-example-gameplay::Health", {
  current: f32, max: f32,
}, { flags: ["rollback"] });

export const DamageZone = m.component("luna-example-gameplay::DamageZone", { damage: f32 });

export const Inside = m.component("luna-example-gameplay::Inside", {
  count: u32, missed: u32, entities: array(entity, 8),
}, { flags: ["output", "rollback"] });

export const HitEvent = m.channel("luna-example-gameplay::HitEvent", {
  target: entity, source: entity, amount: f32, health: f32,
}, { capacity: 4096 });

/** `TriggerEvent.kind` of a body entering a sensor. */
const ENTERED = 0;
const damageable = m.symbol("combat.damageable");

// Membership follows trigger edges, never a scan of all entities.
m.system("track").on(TriggerEvent).fixed().after("luna.physics.events").run((events, cx) => {
  // Each zone changed this step, as it will be written when the run ends.
  const changed = new Map<Entity, ValuesOf<typeof Inside>>();
  events.each((ev) => {
    const other = ev.other, zone = ev.sensor;
    const tags = cx.get(other, Tags);
    if (!tags || !tags.ids.slice(0, tags.count).includes(damageable)) return;
    if (!cx.get(zone, DamageZone)) return;
    // A zone without an `Inside` gets one.
    const set = changed.get(zone) ?? cx.get(zone, Inside)
      ?? { count: 0, missed: 0, entities: new Array(8).fill(0) };
    changed.set(zone, set);
    const at = set.entities.slice(0, set.count).indexOf(other);
    if (ev.kind === ENTERED) {
      if (at >= 0) return;
      if (set.count < set.entities.length) set.entities[set.count++] = other;
      else set.missed++;
    } else if (at >= 0) {
      set.entities.splice(at, 1);
      set.entities.push(0);
      set.count--;
    }
  });
  for (const [zone, set] of changed) cx.commands.insert(zone, Inside, set);
});

// Damage on the zone's timer; hits are intents, the applied damage is data.
m.system("apply_damage").on(TimerFired).fixed().run((events, cx) => {
  // Each target hit this step, as it will be written when the run ends.
  const hurt = new Map<Entity, ValuesOf<typeof Health>>();
  events.each((ev) => {
    const source = ev.entity;
    const zone = cx.get(source, DamageZone), set = cx.get(source, Inside);
    if (!zone || !set) return;
    // f32 arithmetic, as the Rust module's.
    const amount = Math.fround(zone.damage * ev.count);
    for (const target of set.entities.slice(0, set.count)) {
      const h = hurt.get(target) ?? cx.get(target, Health);
      if (!h) continue;
      hurt.set(target, h);
      h.current = Math.max(0, Math.fround(h.current - amount));
      cx.send(HitEvent, { target, source, amount, health: h.current });
    }
  });
  for (const [target, h] of hurt) cx.commands.insert(target, Health, h);
});
