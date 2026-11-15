+++
id = "luna.physics.query.v1.add_force"
summary = "Adds a force (N) to the dynamic body of `entity` for its next step, at the world `point` when `at_point` is 1, else at the center of mass."
+++

Adds a force (N) to the dynamic body of `entity` for its next step, at the world `point` when `at_point` is 1, else at the center of mass; it wakes a sleeping body unless `keep_asleep` is 1. Returns the body's velocity. `INVALID` for a body that is not dynamic or a non-finite vector, `NOT_FOUND` without a body.
