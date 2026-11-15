# Script hosts are modules, and each script they load is a module

A scripting language enters luna as a module that embeds a VM and speaks the same ABI as hot modules. Each script it loads is registered as a child module with its own manifest, so scripts get the module contract: a data contract, systems over declared queries bound to VM functions, capabilities, grants, faults and reload. Script state lives in components and blobs; VM globals are a rebuildable cache; coroutines are allowed only if the host serializes them into the Registry. Code execution for agents is a destructive capability, off by default and sandboxed. We chose this because per-object scripts with lifecycle callbacks scatter order and keep state in objects that reload cannot keep, and because giving scripts the module contract makes them as hot-pluggable, inspectable and safe as any other module.

## Considered options

- **Per-entity scripts with `update` callbacks as the primary model** (MonoBehaviour, Godot node scripts): rejected; a host may offer that shape as a layer over a system.
- **A script engine built into the core**: rejected with ADR 0010; the core stays minimal and languages come and go as modules.

## Consequences

- `module_begin` / `module_end` with a manifest is part of the host ABI, not only the C API.
- A wasm script host's sandbox applies each script's grants intersected with its own.

## Status

The rule stands. The consequence that `module_begin` / `module_end` join the host ABI is superseded by ADR 0023: the script host is a static module that adds each script module to the App as C does, so no host function is needed, and with wasm hot modules removed (ADR 0024) there is no wasm script host whose sandbox intersects grants.

Amended by ADR 0043 (2026-11-14): a script module may carry a module library, one crate of the Rust compiled from its TypeScript and any hand-written Rust, which its host opens and serves through the one host table every hot module uses; it stays one module with one manifest.

Amended by ADR 0050 (2026-11-14): the VM the script host embeds is `luna-js`, luna's own JavaScript engine modeled on official QuickJS, and on the web the browser's for trusted script modules (ADR 0052).
