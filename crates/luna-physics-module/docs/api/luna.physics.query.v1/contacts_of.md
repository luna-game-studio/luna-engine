+++
id = "luna.physics.query.v1.contacts_of"
summary = "The contacts the body of `entity` was solved with in the last step: the other entities, points, normals and impulses."
+++

The contacts the body of `entity` was solved with in the last step, in the order of the other entities' ids: the first `count` (at most 8) of `total`, each with the `other` entity, the mean contact `point`, the `normal` of the other body's surface (pointing at this body) and the `impulse` (N·s) applied along it. A sleeping body has none. `NOT_FOUND` when the entity has no body.
