+++
id = "luna.scene.v1.instantiate"
summary = "Copies the tree of `prefab` with its blobs, pointing entity fields inside the tree at the copies."
+++

Copies the tree of `prefab` with its blobs, pointing entity fields inside the tree at the copies and the others at the same entities as before; the copies lose the `luna-ecs::Prefab` tag, the copy's root gets `luna-scene::PrefabInstance` and is attached under `parent` unless it is 0. `NOT_FOUND` if `prefab` or `parent` is dead.

## Example: Copy a prefab's tree; the copy's root comes back

```eval
import { scene, Transform } from "luna.scene";
import { Prefab } from "luna.core";
const prefab = luna.registry.spawn([[Transform, { translation: [0, 1, 0] }], [Prefab, {}]]);
const copy = luna.api(scene).instantiate({ prefab }).root;
return { prefab, copy, at: luna.registry.get(copy, Transform).translation };
```
