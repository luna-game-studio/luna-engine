+++
id = "luna-renderer::MeshInstance"
summary = "Draws mesh entity `mesh` with material entity `material` at the entity's pose."
+++

Draws mesh entity `mesh` with material entity `material` (none: the default material) at the entity's `luna-scene` pose (`RenderTransform`, else `GlobalTransform`) while it is visible. Cluster slot `s` of the mesh draws slot `s` of the material (see `Material`).
