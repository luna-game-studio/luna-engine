+++
id = "op.scene.save_load"
summary = "Save a subtree of entities as a scene file and load or instantiate it again."
keywords = ["scene", "prefab", "save", "load", "instantiate"]
refs = ["scene.save", "scene.load", "luna.scene.v1.instantiate"]
+++

A tree of entities becomes reusable data and comes back with its references remapped.

1. Build the tree in `script.eval` with `luna.registry.spawn` and `luna.registry.attach`; give
   entities `luna-scene::Transform`.
2. Save it with `scene.save` (the root entity); the result is the entity file as JSON
   (`{"scene": {…}, "entity": [{"name": …}, …]}`), as bytes with `binary`, or written to a project
   file with `path`.
3. Load it under a parent with `scene.load`, or copy a prefab already in the Registry with
   `luna.scene.v1` `instantiate`.

## Example: Build a two-entity tree and save it as an entity file

```eval
import { Transform } from "luna.scene";
const root = luna.registry.spawn([[Transform, { translation: [0, 1, 0] }]]);
luna.registry.attach(luna.registry.spawn([[Transform, {}]]), root);
return luna.invoke("scene.save", { root });
```
