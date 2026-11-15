+++
id = "luna-physics-module::Ragdoll"
summary = "A ragdoll of `luna.physics`; its parts are entities with `RagdollPart`."
+++

A ragdoll of `luna.physics`; its parts are entities with `RagdollPart`. The entity's `Transform` follows the root part. Despawning it, or any part, removes the whole ragdoll.

## Example: Every ragdoll's state and the poses of its parts (child entities with RagdollPart)

```eval
import { Ragdoll, RagdollPart, RagdollState } from "luna.physics";
import { Transform } from "luna.scene";
import { Hierarchy } from "luna.core";
return luna.registry.query(Ragdoll).map((e) => {
  const parts = [];
  for (let c = luna.registry.get(e, Hierarchy)?.first_child; c; c = luna.registry.get(c, Hierarchy).next_sibling) {
    const p = luna.registry.get(c, RagdollPart);
    if (p) parts.push({ entity: c, joint: p.joint, at: luna.registry.get(c, Transform)?.translation });
  }
  return { entity: e, state: luna.registry.get(e, RagdollState), parts };
});
```

## Example: Remove the ragdolls: despawn each root, its parts go with it

```eval
import { Ragdoll } from "luna.physics";
const gone = luna.registry.query(Ragdoll);
for (const e of gone) luna.registry.despawn(e);
return gone;
```
