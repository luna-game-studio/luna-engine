+++
id = "luna-physics-module::SoftBody"
summary = "A soft body of `luna.physics`, made from `settings`, an entity holding its settings blob."
+++

A soft body of `luna.physics`, made from `settings`, an entity holding its settings blob. The entity's `Transform` follows the body (the center of its vertices); vertices are relative to it. Despawning the entity removes the soft body.

## Example: Every soft body's state and vertex count (the vertices blob holds x, y, z f32s per vertex)

```eval
import { blob } from "luna";
import { SoftBody, SoftBodyState } from "luna.physics";
const vertices = blob("luna-physics-module::vertices");
return luna.registry.query(SoftBody).map((e) => {
  const bytes = luna.registry.blob(e, vertices);
  return { entity: e, state: luna.registry.get(e, SoftBodyState), vertices: bytes ? bytes.length / 12 : 0 };
});
```

## Example: Pin vertices 0 and 15 of every soft body: its pins blob lists every pinned vertex (u32s)

```eval
import { blob } from "luna";
import { SoftBody } from "luna.physics";
const pins = blob("luna-physics-module::soft_pins");
const pinned = luna.registry.query(SoftBody);
for (const e of pinned) luna.registry.setBlob(e, pins, new Uint32Array([0, 15]));
return pinned;
```

## Example: Remove the soft bodies: despawn their entities

```eval
import { SoftBody } from "luna.physics";
const gone = luna.registry.query(SoftBody);
for (const e of gone) luna.registry.despawn(e);
return gone;
```
