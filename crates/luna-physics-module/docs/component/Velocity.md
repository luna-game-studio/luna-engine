+++
id = "luna-physics-module::Velocity"
summary = "Linear (m/s) and angular (rad/s) velocity of a body."
+++

Linear (m/s) and angular (rad/s) velocity of a body. Written by the module every frame the body is awake; a value set by a game or agent is applied to the body.

## Example: Set a body's velocity; the next fixed step takes it

```eval
import { RigidBody, Velocity } from "luna.physics";
const body = luna.registry.query(RigidBody, Velocity).find((e) => luna.registry.get(e, RigidBody).motion_type === 2);
luna.registry.set(body, Velocity, { linear: [0, 5, 0], angular: [0, 0, 0] });
return luna.registry.get(body, Velocity);
```
