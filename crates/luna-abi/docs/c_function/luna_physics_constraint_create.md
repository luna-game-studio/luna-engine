+++
id = "luna_physics_constraint_create"
summary = "Creates a constraint of `type` (`fixed`, `hinge`, `slider`, `six_dof`, ...) between two bodies."
+++

Creates a constraint of `type` (`fixed`, `point`, `distance`, `hinge`, `slider`, `cone`, `swing_twist`, `six_dof`, `path`, `pulley`, `gear`, `rack_and_pinion`) between `body1` (0 for the world) and `body2` with JSON settings (the fields of Jolt's `<Type>ConstraintSettings` in snake case, `space` world or local; empty for the defaults) and writes the constraint's entity: a joint entity with `PhysicsJoint` and its type's component.

## Params

- `app`: The App.
- `type`: The type name.
- `type_len`: Length of `type` in bytes.
- `body1`: The first body's entity; 0 for the world.
- `body2`: The second body's entity.
- `settings`: Settings JSON.
- `settings_len`: Length of `settings` in bytes.
- `out_entity`: Receives the entity id.
