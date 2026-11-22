+++
id = "raycast::Probe"
summary = "A ray probe: every update it casts down from `origin` and holds the entity hit (0 for none) and the distance."
see_also = ["luna.physics.query.v1.raycast"]
since = "0.1.0"
+++

The module's parallel system `raycast.probe` calls `luna.physics.query.v1` `raycast` from its chunks for each probe, straight down up to 1000 m, and writes `hit` and `distance`.
