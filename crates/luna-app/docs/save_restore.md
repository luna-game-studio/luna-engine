+++
id = "op.ecs.save_restore"
summary = "Save the whole Registry as a snapshot and restore it later, or load its entities as new ones."
keywords = ["save game", "snapshot", "rollback", "checkpoint"]
refs = ["ecs.snapshot.save", "ecs.snapshot.restore"]
+++

The Registry returns exactly to a saved state, keeping entity ids.

1. Call `ecs.snapshot.save` (with `channels` to keep events) and keep the returned bytes.
2. Call `ecs.snapshot.restore` with them to replace the Registry; with `remap` the entities are
   added as new ones instead.

## Example

```invoke
[{"id": "ecs.snapshot.save", "args": {}}]
```
