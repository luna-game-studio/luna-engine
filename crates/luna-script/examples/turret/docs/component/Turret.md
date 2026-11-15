+++
id = "game.turret::Turret"
summary = "A turret that casts a ray along +Z up to `range` every fixed step and fires at the first body hit, then cools down."
+++

The `game.turret.aim` system casts from the turret's `Transform` through `luna.physics.query.v1`, sends `game.turret::Fired`, keeps the body as `target`, counts `shots` and waits `cooldown` seconds (1 after a shot) before casting again.
