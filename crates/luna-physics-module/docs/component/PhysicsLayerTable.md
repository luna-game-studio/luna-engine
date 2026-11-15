+++
id = "luna-physics-module::PhysicsLayerTable"
summary = "The object layers and which of them collide, on the `luna.physics` singleton."
+++

The object layers and which of them collide, on the `luna.physics` singleton. Layers `0..count` exist; layer `i` puts its bodies into broadphase layer `broad_phase[i]` (one tree each), takes only static bodies when bit `i` of `static_only` is set (a moving body there would pass through the static bodies it should rest on), and collides with layer `j` when bit `j` of `collides[i]` or bit `i` of `collides[j]` is set. A change rebuilds the world at the next sync-in with every body kept (and woken). A table that is invalid or would leave a body in a layer that no longer exists or allows its motion type is logged and replaced by the layers the world runs with.

## Example: The object layer table on the luna.physics singleton: which layers collide

```eval
import { PhysicsLayerTable } from "luna.physics";
const t = luna.registry.get(luna.registry.singleton("luna.physics"), PhysicsLayerTable);
const collide = [];
for (let a = 0; a < t.count; a++) for (let b = a; b < t.count; b++) if (t.collides[a] & (1 << b)) collide.push([a, b]);
return { layers: t.count, static_only: t.static_only, collide };
```

## Example: Add layer 2, which collides with layer 1 and itself

```eval
import { PhysicsLayerTable } from "luna.physics";
const physics = luna.registry.singleton("luna.physics");
const t = luna.registry.get(physics, PhysicsLayerTable);
const collides = [...t.collides];
collides[1] |= 1 << 2;
collides[2] = (1 << 1) | (1 << 2);
luna.registry.set(physics, PhysicsLayerTable, { count: Math.max(t.count, 3), collides });
return luna.registry.get(physics, PhysicsLayerTable).count;
```
