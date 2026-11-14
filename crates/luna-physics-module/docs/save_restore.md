+++
id = "op.physics.save_restore"
summary = "Save the physics state and restore it later to replay the same simulation."
keywords = ["save", "restore", "rollback", "replay", "determinism"]
refs = [
    "physics.state.save",
    "physics.state.restore",
    "ecs.snapshot.save",
    "luna-physics-module::PhysicsSavedState",
    "luna-physics-module::PhysicsSettings",
    "physics.step",
]
+++

The simulation continues exactly from a saved state.

1. Call `physics.state.save` with a name to keep the current state.
2. Run the simulation, then call `physics.state.restore` with the same name to go back.
3. For a save game, call `physics.state.save` and then `ecs.snapshot.save` before the next step: the
   snapshot holds the state on the `luna.physics` singleton, and `ecs.snapshot.restore` continues it
   bit for bit. A snapshot without it restores cold (deterministic, warm starting lost).
4. Pause with `paused` of `PhysicsSettings` on the `luna.physics` singleton and step precisely with
   `physics.step`.
