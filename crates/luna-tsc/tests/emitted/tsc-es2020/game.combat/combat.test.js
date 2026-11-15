// Tests of the combat script module, run on every backend by
// `luna_script::testing::check_script_module` and in the browser smoke. Each `test_*` export
// gets a fresh App with the module and the engine modules it requires.
import { Health, HitEvent } from "game.combat";
/** Loads a 4 x 2 x 4 zone at the origin dealing `damage` every half second; returns its root. */
function zone(t, damage) {
    const scene = {
        scene: {
            DamageZone: { damage },
            Timer: { remaining: 0.5, period: 0.5, flags: ["repeat"] },
            RigidBody: { shape: "&zone_shape", motion_type: "static", layer: 0, sensor: true },
            Transform: {},
        },
        entity: [{ name: "zone_shape", shape: { kind: "box", half_extents: [2, 1, 2] } }],
    };
    return t.invoke("scene.load", { scene }).root;
}
/** Loads a floating body at `x` with 100 health, tagged `combat.damageable` if `tagged`. */
function creature(t, x, tagged) {
    const ids = new Array(15).fill(0);
    if (tagged)
        ids[0] = t.registry.symbol("combat.damageable");
    const scene = {
        scene: {
            Health: { current: 100, max: 100 },
            Tags: { count: tagged ? 1 : 0, ids },
            RigidBody: { shape: "&body_shape", gravity_factor: 0, allow_sleeping: false },
            Transform: { translation: [x, 0, 0] },
        },
        entity: [{ name: "body_shape", shape: { kind: "sphere", radius: 0.5 } }],
    };
    return t.invoke("scene.load", { scene }).root;
}
export function test_a_zone_hurts_only_the_damageable_body_inside_it(t) {
    const z = zone(t, 5);
    const victim = creature(t, 0, true), untagged = creature(t, 1, false);
    const outside = creature(t, 10, true);
    // One second at 60 Hz plus the step whose physics reports the bodies inside.
    t.fixed(61);
    const health = [victim, untagged, outside].map((e) => t.registry.get(e, Health).current);
    t.equal(health, [90, 100, 100]);
    const hits = t.registry.events(HitEvent, 0);
    t.equal(hits.len, 2);
    for (let i = 0; i < hits.len; i++) {
        t.equal([hits.target(i), hits.source(i), hits.amount(i), hits.health(i)], [victim, z, 5, 95 - 5 * i]);
    }
}
export function test_health_stops_at_zero(t) {
    zone(t, 60);
    const victim = creature(t, 0, true);
    t.fixed(61);
    t.equal(t.registry.get(victim, Health).current, 0);
    const hits = t.registry.events(HitEvent, 0);
    t.equal([hits.health(0), hits.health(1)], [40, 0]);
}
//# sourceMappingURL=combat.test.js.map