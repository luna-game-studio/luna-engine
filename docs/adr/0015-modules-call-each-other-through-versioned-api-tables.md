# Modules call each other through versioned API tables brokered by the host

Per-frame calls between modules (a raycast from a gameplay system, platform services, an importer) go through API tables: a module provides a table under a versioned name (`luna.physics.query.v1`) whose entries take and return POD layouts and carry a thread class; another module lists it in its manifest, which makes the provider a dependency; every call goes through one host function, `api_call`. Static Rust modules get generated typed facades over the same entries, so no build has a private path. The host ABI and every API table are described in machine-readable files and may only grow (append-only, checked against a lock file); ABI 2 is the baseline. Capabilities stay JSON and run between frames for agents and tools. We chose this because module-to-module Rust calls (the facade into `luna_ui`, physics into the renderer) and C functions that pack JSON for capabilities cannot be reached by hot modules, C or scripts, while capabilities are too slow for per-frame work.

## Considered options

- **Host-owned tables only, modules never provide them** (The Machinery's registry is host-owned in the research note): rejected. With every engine feature a module, the code behind a raycast is the physics module; the host can broker the table but cannot own it.
- **Direct Rust calls for static modules**: rejected. It recreates the privilege ADR 0010 removes.
- **WIT and the wasm Component Model as the interface format**: rejected for now. wasmi has no Component Model support; a JSON description plus integers and byte ranges works for function tables and wasm imports alike.

## Consequences

- One provider per table name is enabled at a time, so an implementation can be swapped by another module providing the same table.
- Reloading a provider unloads and reloads its users around it; data stays, so this is cheap.

## Status

ADR 0024 removes wasm hot modules: the module builds are `static` and `native`, and scripts are the flexible, cross-platform extension (ADR 0023).

ADR 0046 moves each table's description into the code that provides it (`api!` in Rust, `api()` in TypeScript); the description is generated JSON and the lock a snapshot a test writes. The tables, the append-only rule and the lock stay.
