+++
id = "op.combat.damage_zone"
summary = "Place a damage zone that hurts damageable entities standing in it each time its timer fires."
keywords = ["damage", "zone", "hazard", "health", "trap"]
refs = [
    "luna-example-gameplay::DamageZone",
    "luna-example-gameplay::Inside",
    "luna-example-gameplay::Health",
    "luna-example-gameplay::HitEvent",
    "luna-logic::Timer",
    "luna-logic::Tags",
    "scene.load",
    "physics.step",
]
+++

Entities tagged `combat.damageable` with a `Health` lose health while they stand inside an area, and
each hit is recorded.

1. Load a scene whose root is a sensor `RigidBody` with a `DamageZone` (damage per hit) and a
   repeating `luna-logic::Timer` (its period is the hit interval), and a child with the zone's shape
   blob.
2. Give each target a `Health`, a body and the `combat.damageable` tag in its `luna-logic::Tags`
   (the symbol `luna.registry.symbol("combat.damageable")` returns in `script.eval`).
3. Step the simulation: targets inside lose `damage` health each time the timer fires, and
   `luna-example-gameplay::HitEvent` records each hit (read it with
   `luna.registry.events(HitEvent, since)` in `script.eval`).

## Example: A 4 x 2 x 4 zone dealing 5 damage every half second

```invoke
[
  {"id": "scene.load", "args": {"scene": {
    "scene": {"DamageZone": {"damage": 5}, "Timer": {"remaining": 0.5, "period": 0.5, "flags": ["repeat"]},
              "RigidBody": {"shape": "&zone_shape", "motion_type": "static", "layer": 0, "sensor": true},
              "Transform": {}},
    "entity": [{"name": "zone_shape", "shape": {"kind": "box", "half_extents": [2, 1, 2]}}]}}},
  {"id": "physics.step", "args": {"steps": 60}}
]
```
