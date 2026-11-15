import { array, channel, component, entity, f32, symbol, system, u32 } from "luna";
import { FixedTime } from "luna.core";
import { Tags, TimerFired } from "luna.logic";
import { TriggerEvent } from "luna.physics";
const Health = component("luna-example-gameplay::Health", {
  current: f32,
  max: f32
}, { flags: ["rollback"] });
const DamageZone = component("luna-example-gameplay::DamageZone", { damage: f32 });
const Inside = component("luna-example-gameplay::Inside", {
  count: u32,
  missed: u32,
  entities: array(entity, 8)
}, { flags: ["output", "rollback"] });
const HitEvent = channel("luna-example-gameplay::HitEvent", {
  target: entity,
  source: entity,
  amount: f32,
  health: f32
}, { capacity: 4096 });
const ENTERED = 0;
function load() {
  const damageable = symbol("combat.damageable");
  let triggers = 0, fired = 0;
  system({
    name: "game.combat.track",
    stage: "fixed",
    after: ["luna.physics.events"],
    query: { read: [FixedTime] },
    reads: [Tags, DamageZone, Inside],
    writes: [Inside],
    readsEvents: [TriggerEvent],
    run(chunk) {
      const ev = chunk.events(TriggerEvent, triggers);
      triggers = ev.next;
      const changed = /* @__PURE__ */ new Map();
      for (let i = 0; i < ev.len; i++) {
        if (ev.step(i) !== chunk.step) continue;
        const other = ev.other(i), zone = ev.sensor(i);
        const tags = chunk.get(other, Tags);
        if (!tags || !tags.ids.slice(0, tags.count).includes(damageable)) continue;
        if (!chunk.get(zone, DamageZone)) continue;
        const set = changed.get(zone) ?? chunk.get(zone, Inside) ?? { count: 0, missed: 0, entities: new Array(8).fill(0) };
        changed.set(zone, set);
        const at = set.entities.slice(0, set.count).indexOf(other);
        if (ev.kind(i) === ENTERED) {
          if (at >= 0) continue;
          if (set.count < set.entities.length) set.entities[set.count++] = other;
          else set.missed++;
        } else if (at >= 0) {
          set.entities.splice(at, 1);
          set.entities.push(0);
          set.count--;
        }
      }
      for (const [zone, set] of changed) chunk.commands.insert(zone, Inside, set);
    }
  });
  system({
    name: "game.combat.apply_damage",
    stage: "fixed",
    query: { read: [FixedTime] },
    reads: [DamageZone, Inside, Health],
    writes: [Health],
    readsEvents: [TimerFired],
    sends: [HitEvent],
    run(chunk) {
      const ev = chunk.events(TimerFired, fired);
      fired = ev.next;
      const hurt = /* @__PURE__ */ new Map();
      for (let i = 0; i < ev.len; i++) {
        if (ev.step(i) !== chunk.step) continue;
        const source = ev.entity(i);
        const zone = chunk.get(source, DamageZone), set = chunk.get(source, Inside);
        if (!zone || !set) continue;
        const amount = Math.fround(zone.damage * ev.count(i));
        for (const target of set.entities.slice(0, set.count)) {
          const h = hurt.get(target) ?? chunk.get(target, Health);
          if (!h) continue;
          hurt.set(target, h);
          h.current = Math.max(0, Math.fround(h.current - amount));
          chunk.send(HitEvent, { target, source, amount, health: h.current });
        }
      }
      for (const [target, h] of hurt) chunk.commands.insert(target, Health, h);
    }
  });
}
export {
  DamageZone,
  Health,
  HitEvent,
  Inside,
  load
};
//# sourceMappingURL=combat.js.map
