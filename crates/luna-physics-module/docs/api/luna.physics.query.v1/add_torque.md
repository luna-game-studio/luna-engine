+++
id = "luna.physics.query.v1.add_torque"
summary = "Adds a torque (N·m) to the dynamic body of `entity` for its next step; `point` and `at_point` are ignored, `keep_asleep` as in `add_force`."
+++

Adds a torque (N·m) to the dynamic body of `entity` for its next step; `point` and `at_point` are ignored, `keep_asleep` as in `add_force`. Returns the body's velocity. `INVALID` for a body that is not dynamic or a non-finite vector, `NOT_FOUND` without a body.
