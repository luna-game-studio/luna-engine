+++
id = "luna.physics.query.v1.shape_cast"
summary = "Sweeps a shape from `position` with `rotation` (x, y, z, w; all zeros is no rotation) by `direction` (meters) and reports the first body it touches."
+++

Sweeps a shape from `position` with `rotation` (x, y, z, w; all zeros is no rotation) by `direction` (meters) and reports the first body it touches: `fraction` of the sweep done at the hit, `distance`, `point` and `normal` on the body hit, `penetration_depth` when it starts inside (fraction 0). The shape is that of shape entity `shape`, or with none the primitive `kind` (0 box of half extents `size`, 1 sphere of radius `size[0]`, 2 capsule and 3 cylinder of half height `size[0]` and radius `size[1]`). `layers` holds a bit per object layer to report (0 reports every layer); `flags` bit 1 leaves sensors out. `NOT_FOUND` for an entity without a valid shape blob, `INVALID` for a bad primitive or a zero sweep.

## Example: Sweep a 0.5 m sphere 40 m down from 20 m

```eval
import { query } from "luna.physics";
const hit = luna.api(query).shape_cast({ kind: 1, size: [0.5, 0, 0], position: [0, 20, 0], direction: [0, -40, 0] });
return hit.entity ? { entity: hit.entity, fraction: hit.fraction, point: hit.point } : null;
```
