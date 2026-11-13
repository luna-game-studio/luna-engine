# Systems declare access and order by labels in a sequential schedule

Every system, in every build, registers a stage, labels, `before`/`after` constraints against its own systems or other modules' exported labels, and the components, singletons, blobs, channels and APIs it reads and writes. Order within a stage is a stable topological sort tie-broken by module load order and then registration order, so reload never reorders systems. One fixed stage, `Fixed`, runs zero or more times per frame; order inside it comes from labels around its built-in anchor `fixed.gameplay` (unconstrained systems sit at the anchor, engine input and timers declare `before` it, physics and propagation `after` it), as Unity has one `FixedUpdate` before its physics step. The schedule stays sequential; parallelism is row ranges inside a system. Debug builds check accesses against the declaration. We chose this because reload today moves a module's systems to the end of their stage, physics and hair depend on insertion order, and static systems declare nothing while hot ones do.

## Considered options

- **A parallel scheduler inferred from access** (Bevy): rejected. Order varies wherever constraints are missing, and determinism would need every ambiguity to be an error; R2.3 keeps the schedule sequential.
- **Order only by stage and module dependency** (Flecs' advice): rejected as too coarse for gameplay ("input before movement before camera"). Its point is kept: cross-module constraints name exported labels, never private systems.
- **Several fixed stages** (Bevy's `FixedFirst`, `FixedPreUpdate`, `FixedUpdate`, `FixedPostUpdate`): rejected. Labels already order work inside a stage; one `Fixed` stage with an anchor label is enough, as Unity's single `FixedUpdate` shows.
- **Before/after edges to any system of any module**: rejected. They tie modules to each other's internals and break when an implementation is swapped.

## Consequences

- `schedule.list` shows agents the resolved order and who touches what.
- Physics' private accumulator goes; physics runs in `Fixed` after `fixed.gameplay`, and gameplay that needs this step's physics results declares `after("luna.physics.events")`.

## Status

ADR 0028: every system declares its access, but what a declaration is held to depends on the build. A hot or script module's declaration is checked against its grants when it registers, in every build. A static module's declaration is registered as given; the debug-build check that a system's accesses stay within its declaration is the only one it meets, and a release build checks nothing of it.
