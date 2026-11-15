+++
id = "luna_physics_constraint_set_motor"
summary = "Sets a constraint's motor state and targets from a JSON object: `state` (`off`, `velocity`, `position`, `position_and_velocity`) and the `target_*` fields."
+++

Sets a constraint's motor state and targets from a JSON object: `state` (`off`, `velocity`, `position`, `position_and_velocity`; swing twist also `swing_state`, `twist_state`, six DOF `states` by axis) and the `target_*` fields of the joint's component.

## Params

- `app`: The App.
- `entity`: The entity id.
- `motor`: The `motor` argument.
- `motor_len`: The `motor_len` argument.
