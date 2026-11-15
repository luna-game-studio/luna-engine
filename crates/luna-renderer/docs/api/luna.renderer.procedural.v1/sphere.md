+++
id = "luna.renderer.procedural.v1.sphere"
summary = "Spawns a mesh entity holding a unit sphere with cluster LODs; returns the entity and its triangle, cluster and level counts."
see_also = ["luna-renderer::MeshInstance"]
+++

`subdivisions` grid cells per cube face edge, 1..=128 (0 for 16): 12 * n^2 triangles. Draw it with a `luna-renderer::MeshInstance` whose `mesh` is the entity; despawning the entity frees the mesh. `INVALID` for more than 128 subdivisions, `FAILED` in the web build, which has no mesh builder.

## Example: Build a 768-triangle sphere and draw it with a mesh instance

```eval
import { procedural, MeshInstance } from "luna.renderer";
import { Transform } from "luna.scene";
const made = luna.api(procedural).sphere({ subdivisions: 8 });
const ball = luna.registry.spawn([[Transform, { translation: [0, 3, 0] }], [MeshInstance, { mesh: made.mesh }]]);
return { ball, mesh: made.mesh, triangles: made.triangles };
```
