+++
id = "luna.physics.query.v1.overlap_shape"
summary = "Entities whose bodies touch a shape placed at `position` with `rotation`, in id order: the first `count` (at most 16) of `total`."
+++

Entities whose bodies touch a shape placed at `position` with `rotation`, in id order: the first `count` (at most 16) of `total`. The shape and the filter as in `shape_cast`; `direction` is ignored.

## Example: The bodies a 2 m box around the origin touches, and those containing a point

```eval
import { query } from "luna.physics";
const q = luna.api(query);
const boxed = q.overlap_shape({ kind: 0, size: [2, 2, 2], position: [0, 0, 0] });
const touching = boxed.entities.slice(0, boxed.count);
const at = q.overlap_point({ point: [0, -0.5, 0] });
return { touching, total: boxed.total, containing: at.entities.slice(0, at.count) };
```
