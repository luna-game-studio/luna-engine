+++
id = "luna-physics-module::PhysicsGroupFilter"
summary = "A collision group filter table: bodies naming its `handle` with equal group ids collide unless their sub groups are a pair in its blob."
+++

A collision group filter table: bodies whose `RigidBody::group_filter` is `handle` and whose `group_id`s are equal collide unless their `sub_group_id`s are a pair in the entity's blob `luna-physics-module::group_filter_pairs` (little-endian `u32` pairs); different group ids always collide. `sub_groups` (1 to 4096) counts the sub groups. Any entity may hold one; the module's own tables are children of the `luna.physics` singleton. A change applies at the next sync-in, to bodies made from then on and to live bodies naming the handle. Of two tables with one handle the one on the lower entity is used; pairs naming a sub group that does not exist or the same one twice are left out (both logged).

## Example: A table of 4 sub groups where sub groups 0 and 1 pass through each other; bodies name its handle

```eval
import { blob } from "luna";
import { PhysicsGroupFilter } from "luna.physics";
const taken = luna.registry.query(PhysicsGroupFilter).map((e) => luna.registry.get(e, PhysicsGroupFilter).handle);
const handle = Math.max(-1, ...taken) + 1;
const table = luna.registry.spawn([[PhysicsGroupFilter, { handle, sub_groups: 4 }]]);
luna.registry.setBlob(table, blob("luna-physics-module::group_filter_pairs"), new Uint32Array([0, 1]));
luna.registry.attach(table, luna.registry.singleton("luna.physics"));
return handle;
```
