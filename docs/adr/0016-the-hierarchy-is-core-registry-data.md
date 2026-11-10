# The hierarchy is core Registry data with linked despawn

Parent and child links are a managed core component, `Hierarchy` (parent, first and last child, next and previous sibling), maintained only by the Registry through `attach`, `detach` and `move_before`, which Rust, commands, hot modules, C and agents all call. Despawning an entity despawns its subtree. Queries cannot write the component. Transforms and visibility are not core: `luna.scene` propagates them over these links, and the UI keeps its own geometry on the same links. We chose this because UI had its own five-link tree with request components for C and a repair system for raw despawns, the demo kept pools of wheel entities for lack of children, and a hierarchy edited by many writers needs one owner to stay consistent.

## Considered options

- **Parent field only, children found by query** (Bevy's `ChildOf` without `Children`): rejected. UI needs ordered siblings and fast traversal, and keeping a children list consistent would need hooks.
- **Relationships as pairs** (Flecs): deferred. Entity fields cover joints, effects and targets; pairs add table fragmentation and a query feature nobody needs yet.
- **Hierarchy in `luna.scene`**: rejected. Linked despawn must hold whichever module, C caller or agent despawns, so it belongs to the Registry.

## Consequences

- `luna-ui`'s request components and repair system go away.
- Modules that traverse often keep a pre-order cache rebuilt from the `Hierarchy` change log.
