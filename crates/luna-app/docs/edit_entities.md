+++
id = "op.ecs.edit_entities"
summary = "Spawn an entity, read and change its components by name, and despawn it, with a few lines of script.eval."
keywords = ["entity", "component", "edit", "data", "reflection", "spawn", "query", "singleton"]
refs = ["ecs.component.list"]
+++

Any reflected component of any module can be read and written by name.

1. List the component types and their fields with `ecs.component.list`, or get a module's TypeScript
   declarations with `script.describe`.
2. In `script.eval`, import the component handles from the module's contract module
   (`import { Transform } from "luna.scene"`).
3. Spawn with `luna.registry.spawn([[Transform, { translation: [1, 2, 3] }]])`: missing fields take
   the component's defaults.
4. Find entities with `luna.registry.query(Transform)`, read one with
   `luna.registry.get(e, Transform)` and change fields with
   `luna.registry.set(e, Transform, { ... })`; a module's singleton is
   `luna.registry.singleton(name)`.
5. Remove it with `luna.registry.despawn(e)`; its children go with it.

## Example: Spawn an entity with a Transform, move it and read it back

```eval
import { Transform } from "luna.scene";
const e = luna.registry.spawn([[Transform, { translation: [1, 2, 3] }]]);
luna.registry.set(e, Transform, { translation: [0, 2, 0] });
return { entity: e, transform: luna.registry.get(e, Transform) };
```

## Example: Find the entities that have every given component

```eval
import { Transform } from "luna.scene";
import { RigidBody } from "luna.physics";
const bodies = luna.registry.query(Transform, RigidBody);
return { total: bodies.length, first: bodies.slice(0, 10) };
```

## Example: Read a module's settings from its singleton

```eval
import { RenderSettings } from "luna.renderer";
return luna.registry.get(luna.registry.singleton("luna.renderer"), RenderSettings);
```

## Example: Despawn an entity with its children

```eval
import { Transform } from "luna.scene";
const e = luna.registry.spawn([[Transform, {}]]);
luna.registry.despawn(e);
return luna.registry.get(e, Transform) === undefined;
```
