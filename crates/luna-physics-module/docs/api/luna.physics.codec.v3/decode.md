+++
id = "luna.physics.codec.v3.decode"
summary = "Reads the JSON in blob `luna-scene::value` of `entity` into blob `blob` there."
+++

Reads the JSON in blob `luna-scene::value` of `entity` into blob `blob` there. `luna-physics-module::shape` takes a primitive as `physics.body.create` does (`{"kind": "box", "half_extents": [1, 1, 1]}`, `{"kind": "sphere", "radius": 1}`, `capsule` or `cylinder` with `half_height` and `radius`, lengths in metres); `luna-physics-module::path` takes `{"looping": false, "points": [{"normal": [1, 0, 0], "position": [0, 5, 0], "tangent": [0, -1, 0]}, …]}`. `INVALID` for JSON the blob cannot hold, `NOT_FOUND` for another blob.
