+++
id = "luna.physics.query.v1.apply_impulse"
summary = "Applies an impulse (N·s) to the dynamic body of `entity` at once, at the world `point` when `at_point` is 1, else at the center of mass, waking it."
+++

Applies an impulse (N·s) to the dynamic body of `entity` at once, at the world `point` when `at_point` is 1, else at the center of mass, waking it, and writes its new velocity to `Velocity`. Returns that velocity. `INVALID` for a body that is not dynamic or a non-finite vector, `NOT_FOUND` without a body.

## Example: Kick a dynamic body upwards; the new velocity comes back

```eval
import { query, RigidBody } from "luna.physics";
const body = luna.registry.query(RigidBody).find((e) => luna.registry.get(e, RigidBody).motion_type === 2);
return luna.api(query).apply_impulse({ entity: body, vector: [0, 5, 0] });
```
