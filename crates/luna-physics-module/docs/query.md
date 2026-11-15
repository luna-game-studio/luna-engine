+++
id = "op.physics.query"
summary = "Ask the physics world what is where: ray casts, shape casts and overlaps."
keywords = ["raycast", "line of sight", "hit test", "overlap", "sweep"]
refs = [
    "luna.physics.query.v1.raycast",
    "luna.physics.query.v1.shape_cast",
    "luna.physics.query.v1.overlap_shape",
    "luna-physics-module::PhysicsLayerTable",
    "luna.physics.query.v1.contacts_of",
]
+++

Find the bodies a ray, a moving shape or a volume touches.

1. Cast a ray with `luna.physics.query.v1` `raycast` (origin, direction, max distance); the hit
   names the entity and the point.
2. Sweep a shape with `shape_cast` to find the first body it would touch.
3. List the bodies containing a point with `overlap_point`, or touching a shape with
   `overlap_shape`.
4. Restrict queries to object layers with the `layers` bit mask and leave sensors out with `flags`
   bit 1; the layers themselves are the `PhysicsLayerTable` on the `luna.physics` singleton.
5. The same table serves a module's systems, even inside parallel chunks, and `script.eval`; it also
   reads a body's contacts (`contacts_of`) and live state (`get_body`), and pushes bodies from
   exclusive code with `add_force`, `add_torque` and `apply_impulse`.
