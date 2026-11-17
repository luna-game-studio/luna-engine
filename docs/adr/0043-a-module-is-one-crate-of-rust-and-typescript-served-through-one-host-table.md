# A module is one crate of Rust and TypeScript, served through one host table

A module is one manifest and one name whose code is TypeScript, Rust or both. Its compiled form is one Rust crate: the hand-written Rust part and the Rust `luna-tsc` generates from the TypeScript part in `build.rs`, under one `luna_module!`, a shared library natively and an rlib linked into the engine's one wasm module on the web. A TypeScript-only module that is not compiled stays a manifest and `.ts` files.

The parts call each other as Rust functions: the public functions of the crate's `script` module get generated TypeScript declarations and bindings (imported from `"<module>/rust"`), and every function the TypeScript entry file exports has a Rust symbol, its compiled body or a trampoline into the interpreter. Either part declares components, channels, systems, API tables and capabilities into the module's one contract; a component declared in TypeScript gets a generated `#[repr(C)]` struct and one declared in Rust with `layout!` a generated TypeScript handle, both from the layout descriptor the registration sends. Re-entry inside one module (TypeScript to Rust to TypeScript in one call) is allowed; a call into another module that calls back is `WRONG_PHASE`, as today. Faults and reload are the module's, for both parts.

The module is a script module hosted by `luna.script`, and its library speaks the C ABI (2.6) through the table every hot module receives. The SDK keeps that table in one static per binary, so on the web every linked module shares it: `luna-app`'s table serves both hosts, its functions decoding the C arguments once and calling a `HostScope` trait object that the call's handle names, implemented by the hot host's scope and by `luna.script`'s.

`project.luna` lists the game's own modules in `[module <name>]` sections with the form each takes per build (`interpreted` or `compiled`, with `[when]` overrides). `luna-module build` builds each compiled module as its own crate, typed from the contract files of its requirements, which gain channels and API descriptions. On the web the compiled modules are linked into the wasm module and registered with `luna.script` before any script module loads, and `Project::run` adds linked Rust modules before scanning `module_dirs`.

We chose this because two modules per mixed feature, talking through API tables, would refuse a module its own table (`DependencyCycle`) and re-entry, and would split ownership, checks, reload and faults of one feature in two (#397 §3); and because one crate per project would make every edit's rebuild grow with the whole game (#399 §2.3).

## Considered options

- **Two modules per mixed feature, through API tables**: rejected, for the reasons above.
- **One crate per project**: rejected. The edit loop would rebuild the whole game's code.
- **The hot host owns the module, with QuickJS-NG in every library**: rejected. It adds 1.19 MB per module natively and duplicates the script host's raw functions over the C ABI.
- **A second host table and SDK for script libraries**: rejected. It is a second `luna_module!`, and on the web the one static table cannot hold two.
- **The SDK carrying its table in each `Host`**: rejected. Every host would repeat the table's argument decoding; one table over a trait keeps it in one place.
- **Inheritance across the languages**: rejected. The parts compose through components, functions and API tables (#398 §7.2.6).

## Consequences

- ABI 2.6 appends `spawn_entity`, `chunk_time`, `closure`, `cells`, `call_script` and `fail`, and the optional exports `luna_module_compiled` and `luna_module_call`; compiled systems and API entries use the existing entries with ids from `0x8000_0000` up.
- `luna-abi` gains `layout!` and `luna_module!(…, script = "…")`; `luna-app` gains `HostScope` and a public shadow-copy loader.
- Natively each compiled module is its own shared library and reloads alone; a module whose library is missing or stale runs interpreted.
- `module_dirs` is still scanned for dropped-in modules, which run interpreted.

## Status

Accepted 2026-11-14. Amends ADR 0022 (a script module may carry a library its host links) and ADR 0023 (on the web, a compiled module's library is linked into the engine's wasm build like a source module). Design: `docs/design/compiled-scripts.md`.

Amended by ADR 0055 (2026-11-16): a module's script part is JavaScript (written so, or compiled from TypeScript by the author's tool), and a script-only module that is not compiled is a manifest and `.js` files. The functions of the entry file that the Rust part calls are declared in the Rust part with their parameter and result types; their annotations in a TypeScript source are no longer read.
