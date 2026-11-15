+++
id = "luna-physics-module::VehicleState"
summary = "The vehicle after the last frame: engine RPM, gear (negative reverse, 0 neutral), speed along its forward axis (m/s) and how many wheels touch the ground."
+++

## Example: Every vehicle's engine, gear and speed, and each wheel's state (its child entities)

```eval
import { Vehicle, VehicleState, WheelState } from "luna.physics";
import { Hierarchy } from "luna.core";
return luna.registry.query(Vehicle).map((e) => {
  const wheels = [];
  for (let c = luna.registry.get(e, Hierarchy)?.first_child; c; c = luna.registry.get(c, Hierarchy).next_sibling) {
    const w = luna.registry.get(c, WheelState);
    if (w) wheels.push(w);
  }
  return { entity: e, state: luna.registry.get(e, VehicleState), wheels };
});
```
