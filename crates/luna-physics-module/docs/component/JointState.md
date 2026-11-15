+++
id = "luna-physics-module::JointState"
summary = "Written by the module on a joint entity: whether its constraint exists (`Self::LIVE`)."
+++

Written by the module on a joint entity: whether its constraint exists (`Self::LIVE`), waits for a body or a coupled joint (`Self::DETACHED`) or cannot be made from its components (`Self::INVALID`; the reason is logged).

## Example: A joint's bodies, switch, settings and state

```eval
import { HingeJoint, JointState, PhysicsJoint, RigidBody } from "luna.physics";
const [a, b] = luna.registry.query(RigidBody).filter((e) => luna.registry.get(e, RigidBody).motion_type === 2);
const joint = luna.registry.spawn([[PhysicsJoint, { body1: a, body2: b, enabled: true }], [HingeJoint, {}]]);
return { joint: luna.registry.get(joint, PhysicsJoint), hinge: luna.registry.get(joint, HingeJoint), state: luna.registry.get(joint, JointState) };
```
