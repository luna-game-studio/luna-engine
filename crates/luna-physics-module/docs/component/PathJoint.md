+++
id = "luna-physics-module::PathJoint"
summary = "Settings of a path joint: body 2 follows the path in its blob `luna-physics-module::path`, placed relative to body 1 by `path_position` / `path_rotation`."
+++

Settings of a path joint: body 2 follows the path in the entity's blob `luna-physics-module::path`, placed at `path_position` / `path_rotation` relative to body 1. `rotation_constraint_type` 0 free, 1 around the tangent, 2 around the normal, 3 around the binormal, 4 to the path, 5 fully constrained. Inputs: `motor_state`, `target_velocity` and `target_path_fraction`.
