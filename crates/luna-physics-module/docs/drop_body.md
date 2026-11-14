+++
id = "op.physics.drop_body"
summary = "Drop a rigid body into the scene, step the simulation and read where it went."
keywords = ["rigid body", "drop", "fall", "gravity", "simulate"]
refs = [
    "luna-physics-module::RigidBody",
    "luna.physics.codec.v3.decode",
    "physics.step",
    "luna.physics.query.v1.get_body",
    "physics.stats",
]
+++

A dynamic body falls under gravity and its pose can be read back.

1. Make each shape: an entity whose `luna-scene::value` blob holds the shape as JSON
   (`{"kind": "box", "half_extents": [1, 1, 1]}`, `{"kind": "sphere", "radius": 1}`, `capsule` or
   `cylinder` with `half_height` and `radius`), decoded into its shape blob by
   `luna.physics.codec.v3` `decode`.
2. Spawn a static ground: `Transform` and `RigidBody` naming the shape with `motion_type` 0 on
   `layer` 0.
3. Spawn a dynamic body above it: `RigidBody` naming its shape; the defaults make it dynamic on
   layer 1 with gravity.
4. Advance with `physics.step` (or let frames run), then read the pose from `Transform` and the live
   body with `luna.physics.query.v1` `get_body`.
5. Check the world's counters with `physics.stats`.

## Example: A ground box and a ball 4 m above it; physics.step drops the ball

```eval
import { blob, utf8 } from "luna";
import { codec, RigidBody } from "luna.physics";
import { Transform } from "luna.scene";
const shape = (text) => {
  const s = luna.registry.spawn([]);
  luna.registry.setBlob(s, blob("luna-scene::value"), utf8(text));
  luna.api(codec).decode({ entity: s, blob: blob("luna-physics-module::shape").id });
  return s;
};
const box = shape('{"kind": "box", "half_extents": [10, 0.5, 10]}');
const ground = luna.registry.spawn([[Transform, { translation: [0, -0.5, 0] }], [RigidBody, { shape: box, motion_type: 0, layer: 0 }]]);
const sphere = shape('{"kind": "sphere", "radius": 0.5}');
const ball = luna.registry.spawn([[Transform, { translation: [0, 4, 0] }], [RigidBody, { shape: sphere }]]);
luna.registry.attach(box, ground);
luna.registry.attach(sphere, ball);
return { ground, ball };
```
