+++
id = "luna.physics.query.v1.raycast"
summary = "The first body a ray hits within `max_distance`, from any chunk; object layers and sensors can be filtered out."
+++

The first body hit by the ray from `origin` along `direction` (its length does not matter) within `max_distance`: its entity (none when nothing was hit), `distance`, `fraction` of `max_distance`, the hit `point`, the surface `normal` and the `sub_shape` id. Solid convex shapes: a ray starting inside one hits it at distance 0. `layers` holds a bit per object layer to report (0 reports every layer); `flags` bit 1 leaves sensors out. `INVALID` for a zero or non-finite direction or a negative `max_distance`; `FAILED` while `luna.physics` holds no simulation.

## Example: Cast a ray straight down from 20 m and report the first body hit

```eval
import { query } from "luna.physics";
const hit = luna.api(query).raycast({ origin: [0, 20, 0], direction: [0, -1, 0], max_distance: 100, layers: 0 });
return hit.entity ? { entity: hit.entity, distance: hit.distance, point: hit.point, normal: hit.normal } : null;
```
