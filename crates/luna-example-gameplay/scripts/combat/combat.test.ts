// Tests of the combat script module, run on every backend by
// `luna_script::testing::check_script_module` and in the browser smoke. Each `test_*` export
// gets a fresh App with the module and the engine modules it requires.

import type { Entity, Test } from "luna";
import { Health, HitEvent } from "game.combat";

/** Loads a 4 x 2 x 4 zone at the origin dealing `damage` every half second; returns its root. */
function zone(t: Test, damage: number): Entity {
  const scene = { entities: [
    { id: 1, components: {
      "luna-scene::Transform": { translation: [0, 0, 0] },
      "luna-physics-module::RigidBody": { shape: 2, motion_type: 0, layer: 0, sensor: true,
        allowed_dofs: 63, group_filter: 4294967295 },
      "luna-example-gameplay::DamageZone": { damage },
      "luna-example-gameplay::Inside": {},
      "luna-logic::Timer": { remaining: 0.5, period: 0.5, flags: 1 } } },
    { id: 2, parent: 1,
      blobs: { "luna-physics-module::shape": { kind: "box", half_extents: [2, 1, 2] } } } ] };
  return t.invoke("scene.load", { scene }).root;
}

/** Loads a floating body at `x` with 100 health, tagged `combat.damageable` if `tagged`. */
function creature(t: Test, x: number, tagged: boolean): Entity {
  const ids = new Array(15).fill(0);
  if (tagged) ids[0] = t.world.symbol("combat.damageable");
  const scene = { entities: [
    { id: 1, components: {
      "luna-scene::Transform": { translation: [x, 0, 0] },
      "luna-physics-module::RigidBody": { shape: 2, motion_type: 2, layer: 1,
        allow_sleeping: false, allowed_dofs: 63, group_filter: 4294967295, gravity_factor: 0 },
      "luna-example-gameplay::Health": { current: 100, max: 100 },
      "luna-logic::Tags": { count: tagged ? 1 : 0, ids } } },
    { id: 2, parent: 1, blobs: { "luna-physics-module::shape": { kind: "sphere", radius: 0.5 } } } ] };
  return t.invoke("scene.load", { scene }).root;
}

export function test_a_zone_hurts_only_the_damageable_body_inside_it(t: Test): void {
  const z = zone(t, 5);
  const victim = creature(t, 0, true), untagged = creature(t, 1, false);
  const outside = creature(t, 10, true);
  // One second at 60 Hz plus the step whose physics reports the bodies inside.
  t.fixed(61);
  const health = [victim, untagged, outside].map((e) => t.world.get(e, Health)!.current);
  t.equal(health, [90, 100, 100]);
  const hits = t.world.events(HitEvent, 0);
  t.equal(hits.len, 2);
  for (let i = 0; i < hits.len; i++) {
    t.equal([hits.target(i), hits.source(i), hits.amount(i), hits.health(i)], [victim, z, 5, 95 - 5 * i]);
  }
}

export function test_health_stops_at_zero(t: Test): void {
  zone(t, 60);
  const victim = creature(t, 0, true);
  t.fixed(61);
  t.equal(t.world.get(victim, Health)!.current, 0);
  const hits = t.world.events(HitEvent, 0);
  t.equal([hits.health(0), hits.health(1)], [40, 0]);
}
