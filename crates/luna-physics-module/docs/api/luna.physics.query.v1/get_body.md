+++
id = "luna.physics.query.v1.get_body"
summary = "The live state of the body of `entity`: pose, velocities, mass, material, layer and sleep state."
+++

The live state of the body of `entity` and the settings it was made with: `body` id, `shape` entity, motion type (0 static, 1 kinematic, 2 dynamic) and quality, layer, `active` (awake), sensor, pose, velocities, mass (0 for static and kinematic bodies), material, damping, degrees of freedom, collision group, step overrides and world bounds. `NOT_FOUND` when the entity has no body.

## Example: The live body of an entity: pose, velocities, mass, layer, bounds

```eval
import { query, RigidBody } from "luna.physics";
const body = luna.registry.query(RigidBody)[0];
const b = luna.api(query).get_body({ entity: body });
return { body, position: b.position, linear_velocity: b.linear_velocity, active: b.active, layer: b.layer };
```
