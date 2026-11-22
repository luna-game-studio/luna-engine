+++
id = "luna-demo::Looks"
summary = "What the demo draws physics objects without a mesh of their own with; the demo scene's root holds it."
+++

Rigid bodies, characters and ragdoll parts get a child entity drawing `sphere` or `cube` scaled to their shape in one of `materials` (by entity index), vehicle wheels a flattened `sphere` in `tire`, soft bodies a dynamic mesh in `cloth`. `demo.bodies` finds new objects in the change logs of `RigidBody`, `Character`, `RagdollPart` and `VehicleWheel`, and rewrites a soft body's mesh when its vertices blob changes.
