+++
id = "luna-ui::UiWorldPanel"
summary = "Shows UI root `root` on this entity's quad and routes the pointer to it."
+++

Shows UI root `root` on this entity's quad and routes the pointer to it. The quad is `size` (local units) centred on the entity's origin in its local XY plane, +Y up: the root's top-left corner is at local `(-size.x / 2, size.y / 2)`, its bottom-right at `(size.x / 2, -size.y / 2)`, so a quad mesh with texture coordinates (0, 0) at the top left whose material samples the root's target texture shows the root as it is routed. The pose is the entity's `luna-scene` one; the root is normally an offscreen root.
