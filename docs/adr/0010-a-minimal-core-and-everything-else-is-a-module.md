# A minimal core, and everything else is a module

The core is the ECS, the schedule, the module host and the ABI; it is not a module and changes only with a restart. Everything else (renderer, physics, UI, platform, the agent link, scenes, gameplay building blocks, a game's features, script hosts and their scripts, third-party extensions) is a Module under one contract: one manifest, one ABI, one lifecycle, one set of rules. How a module is built (static Rust, hot native, wasm), what it is granted and when new code needs a restart are properties in its manifest, not kinds of module. A Plugin stays a bundle of modules (R3.4). This is requirement R11.1a. We chose this because the audit found every engine module had invented its own shape (opaque resources, direct Rust calls, systems outside modules, private status codes) while hot modules were held to rules the static ones ignored, and because a module is the extension unit: an extension is a module someone else wrote.

## Considered options

- **Three tiers (core, engine modules, gameplay and extensions) with different rules**: rejected. Each tier boundary becomes a list of privileges (Rust calls, render passes, resources) that hot modules, C and scripts cannot reach, which is the inconsistency the audit measured.
- **A separate plugin or extension unit with its own manifest** (Unreal plugins, GDExtension beside modules): rejected. luna's Plugin already is the distribution bundle; a second unit would duplicate manifests and lifecycles.
- **The core as a module too**: rejected. Something must own the Registry and load modules; it cannot be disabled by a capability.

## Consequences

- Libraries that do not touch the Registry (`luna-rhi`, `luna-physics`, `luna-text`, …) are wrapped by modules and invisible outside them.
- Every difference between static and hot modules is listed in `docs/design/paradigm.md` §2.4 and removed by a refactor ticket.
- Static modules still need a restart for new code; that is a property of their build, not a weaker contract.

## Status

ADR 0024 removes wasm hot modules: the module builds are `static` and `native`, and scripts are the flexible, cross-platform extension (ADR 0023).

ADR 0028 keeps one difference between static modules and the others: the systems a static module declares are not checked against its grants, because it has no host boundary to check them at, while a hot or script module's are. "One set of rules" holds for the manifest, the lifecycle and the data contract; a module that loads static can be `DENIED` when built native.
