+++
id = "luna-physics-module::PhysicsSettings"
summary = "The simulation settings on the `luna.physics` singleton: gravity, pause, collision steps, solver iterations and sleeping."
+++

The simulation settings, on the `luna.physics` singleton: `gravity` (m/s²), `paused` (fixed steps skip the simulation step; `physics.step` still advances it), `collision_steps` per fixed step, the solver's `num_velocity_steps` and `num_position_steps`, `baumgarte` (the part of the position error corrected per iteration), `penetration_slop` and `speculative_contact_distance` (m), `min_velocity_for_restitution` (m/s) and the sleep settings `allow_sleeping`, `time_before_sleep` (s) and `point_velocity_sleep_threshold` (m/s). The step length is `luna-ecs::FixedTime`'s `dt`. The module applies a change at the next sync-in (the next fixed step). It reads the values clamped to their ranges, and leaves the component as written: `collision_steps` 1 to 16, `num_velocity_steps` 1 to 255, `num_position_steps` 0 to 255, the other numbers at least 0; a non-finite number reads as its default (0 for a gravity component). A missing component is put back with the running settings.

The `luna.physics` singleton holds it with `PhysicsDebugSettings` and `PhysicsLayerTable`; group filter tables and saved states are its children.

## Example: Moon gravity and eight velocity iterations; the next fixed step takes them

```eval
import { PhysicsSettings } from "luna.physics";
const physics = luna.registry.singleton("luna.physics");
luna.registry.set(physics, PhysicsSettings, { gravity: [0, -1.62, 0], num_velocity_steps: 8 });
return luna.registry.get(physics, PhysicsSettings);
```

## Example: Pause the simulation: fixed steps go on without it, physics.step still advances it

```eval
import { PhysicsSettings } from "luna.physics";
luna.registry.set(luna.registry.singleton("luna.physics"), PhysicsSettings, { paused: true });
return luna.invoke("physics.stats", {});
```
