+++
id = "luna-physics-module::PhysicsDebugSettings"
summary = "What physics debug drawing shows over the scene, on the `luna.physics` singleton; `enabled` turns it on."
+++

What physics debug drawing shows, on the `luna.physics` singleton; drawn into the renderer's debug overlay each frame. `enabled` turns it on. Per body: `shapes`, `wireframe` (the default), `bounding_boxes`, `center_of_mass`, `world_transform`, `velocity`, `mass_and_inertia`, `sleep_stats`, `support_function`, `support_direction`, `supporting_face`, `triangle_outlines`, `face_outlines`, `mesh_triangle_groups` and every soft body part (`soft_body_*`); `constraints` with their `constraint_limits` and `constraint_reference_frames`; the `contacts` of the last step; the `broad_phase` tree bounds; `hair` and its `hair_grid`; what the step draws while it runs (`step_*`: contact points, supporting faces, contact point reduction, manifolds, linear cast sweeps, internal edge removal, height field walks, submerged volumes); virtual `characters`, ragdoll `skeletons` and what characters draw while they move (`character_*`). `depth_test` hides what is behind scene geometry. `shape_color` colors shapes by 0 instance, 1 shape type, 2 motion type (the default), 3 sleep, 4 island or 5 material; `soft_body_constraint_color` colors soft body constraints by 0 type (the default), 1 group or 2 order; another value reads as the default.

## Example: Draw the bodies with their bounding boxes and the contacts, colored by sleep state

```eval
import { PhysicsDebugSettings } from "luna.physics";
const physics = luna.registry.singleton("luna.physics");
luna.registry.set(physics, PhysicsDebugSettings, { enabled: true, bounding_boxes: true, contacts: true, shape_color: 3 });
return luna.registry.get(physics, PhysicsDebugSettings).enabled;
```
