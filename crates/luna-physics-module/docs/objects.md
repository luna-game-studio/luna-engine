+++
id = "op.physics.objects"
summary = "Build jointed and controlled objects: constraints, characters, vehicles, soft bodies and ragdolls."
keywords = [
    "joint",
    "constraint",
    "character controller",
    "car",
    "vehicle",
    "cloth",
    "soft body",
    "ragdoll",
]
refs = [
    "luna-physics-module::PhysicsJoint",
    "luna-physics-module::Character",
    "luna-physics-module::VehicleInput",
    "physics.soft.create",
    "physics.ragdoll.create",
]
+++

Pick the components or the capability that make the physics object you need, and the component that
drives it.

1. Joints between two bodies (or a body and the world): an entity with `PhysicsJoint` and one kind
   component (`HingeJoint`, `PointJoint`, ...); motors and targets are fields of the kind component,
   `enabled` switches the joint.
2. A walking character: `Character` naming its shape entity, steered through `CharacterInput`, read
   from `CharacterState`.
3. A wheeled vehicle: `physics.vehicle.create`, driven through `VehicleInput`, read from
   `VehicleState` and its wheels' `WheelState`.
4. Cloth and soft bodies: `physics.soft.create`; pinned vertices are the
   `luna-physics-module::soft_pins` blob of the entity.
5. Ragdolls: `physics.ragdoll.create`, posed with `physics.ragdoll_pose.set` and let go with
   `physics.ragdoll.enable`.
6. Remove any of them by despawning its entity.
