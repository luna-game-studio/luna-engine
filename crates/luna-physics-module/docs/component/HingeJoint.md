+++
id = "luna-physics-module::HingeJoint"
summary = "Settings of a hinge joint."
+++

Settings of a hinge joint. A motor has a spring (mode, [frequency or stiffness, damping]) for position targets and [min, max] force and torque limits. Inputs applied without making the constraint again: `motor_state` (0 off, 1 velocity, 2 position, 3 both), `target_angular_velocity` (rad/s) and `target_angle` (rad).

## Example: Drive a hinge's motor at 2 rad/s (motor_state 0 off, 1 velocity, 2 position)

```eval
import { HingeJoint, PhysicsJoint, RigidBody } from "luna.physics";
const [a, b] = luna.registry.query(RigidBody).filter((e) => luna.registry.get(e, RigidBody).motion_type === 2);
const hinge = luna.registry.spawn([[PhysicsJoint, { body1: a, body2: b, enabled: true }], [HingeJoint, {}]]);
luna.registry.set(hinge, HingeJoint, { motor_state: 1, target_angular_velocity: 2, motor_torque_limits: [-100, 100] });
return luna.registry.get(hinge, HingeJoint).motor_state;
```
