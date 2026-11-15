+++
id = "luna-physics-module::PhysicsJoint"
summary = "A joint of `luna.physics` between the bodies of `body1` (none: the world) and `body2`."
+++

A joint of `luna.physics` between the bodies of `body1` (none: the world) and `body2`. Its kind is the settings component next to it (`HingeJoint`, `SliderJoint`, ...); exactly one. `space` 0 reads the settings' points and axes in world space when the constraint is made (again after an edit or a lost body), 1 relative to each body's center of mass. `priority` orders the solve within an island; the step overrides raise the island's solver iterations (0 uses the settings). Turning `enabled` off keeps the constraint but stops solving it. Despawning the entity or removing this component removes the constraint; losing a body detaches it (see `JointState`) until both bodies exist.

## Example: Join two dynamic bodies at a point: a joint entity with PhysicsJoint and a kind component

```eval
import { PhysicsJoint, PointJoint, RigidBody } from "luna.physics";
import { Transform } from "luna.scene";
const [a, b] = luna.registry.query(RigidBody).filter((e) => luna.registry.get(e, RigidBody).motion_type === 2);
const at = luna.registry.get(a, Transform).translation;
const joint = luna.registry.spawn([
  [PhysicsJoint, { body1: a, body2: b, enabled: true }],
  [PointJoint, { point1: at, point2: at }],
]);
return joint;
```

## Example: Every joint entity with the bodies it joins

```eval
import { PhysicsJoint } from "luna.physics";
return luna.registry.query(PhysicsJoint).map((e) => ({ entity: e, ...luna.registry.get(e, PhysicsJoint) }));
```

## Example: Remove a joint: despawn its entity

```eval
import { PhysicsJoint, PointJoint, RigidBody } from "luna.physics";
const [a, b] = luna.registry.query(RigidBody).filter((e) => luna.registry.get(e, RigidBody).motion_type === 2);
const joint = luna.registry.spawn([[PhysicsJoint, { body1: a, body2: b, enabled: true }], [PointJoint, {}]]);
luna.registry.despawn(joint);
return luna.registry.query(PhysicsJoint).includes(joint);
```

## Example: Switch a joint off; the bodies move freely until it is on again

```eval
import { PhysicsJoint, PointJoint, RigidBody } from "luna.physics";
const [a, b] = luna.registry.query(RigidBody).filter((e) => luna.registry.get(e, RigidBody).motion_type === 2);
const joint = luna.registry.spawn([[PhysicsJoint, { body1: a, body2: b, enabled: true }], [PointJoint, {}]]);
luna.registry.set(joint, PhysicsJoint, { enabled: false });
return luna.registry.get(joint, PhysicsJoint).enabled;
```
