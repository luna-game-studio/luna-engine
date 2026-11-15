+++
id = "luna-physics-module::VehicleInput"
summary = "The driver: `forward` -1..1 (negative reverses), `right` -1..1 steering, `brake` and `hand_brake` 0..1."
+++

The driver: `forward` -1..1 (negative reverses), `right` -1..1 steering, `brake` and `hand_brake` 0..1. A tank turns on the spot with `right` alone.

## Example: Full throttle and a little right on every vehicle (forward and right in -1..1, brakes in 0..1)

```eval
import { Vehicle, VehicleInput } from "luna.physics";
const driven = luna.registry.query(Vehicle);
for (const e of driven) luna.registry.insert(e, VehicleInput, { forward: 1, right: 0.2, brake: 0, hand_brake: 0 });
return driven;
```
