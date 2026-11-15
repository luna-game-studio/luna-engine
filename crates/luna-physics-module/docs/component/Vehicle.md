+++
id = "luna-physics-module::Vehicle"
summary = "A vehicle of `luna.physics` on this entity's `RigidBody` (its chassis); `kind` indexes `VEHICLE_KINDS`."
+++

A vehicle of `luna.physics` on this entity's `RigidBody` (its chassis); `kind` indexes `VEHICLE_KINDS`. Despawning the entity removes the vehicle with its body.

## Example: Remove the vehicles: despawn each chassis, its wheels go with it

```eval
import { Vehicle } from "luna.physics";
const gone = luna.registry.query(Vehicle);
for (const e of gone) luna.registry.despawn(e);
return gone;
```
