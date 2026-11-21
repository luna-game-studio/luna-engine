# Module authoring guide

Written for the paradigm. APIs introduced by a refactor ticket that has not landed are marked with its id (R11-xx).

How to add anything to luna-engine: an engine feature, a game feature, a tool, a script host or a third-party extension. **A module is the extension unit.** There is no separate plugin, extension or gameplay tier: the renderer, physics, UI and your game's combat code are all modules under one contract. The rules behind this guide are in [design/paradigm.md](../design/paradigm.md) (§2, §10); the gameplay side is in [gameplay.md](gameplay.md).

## 1. One contract

Every module, whatever language or build, has:

| Part | What it is | Paradigm |
|---|---|---|
| Manifest | name, semver version, host ABI, entry script or library, `requires`, provided and used APIs, `grants`, `limits`, `determinism`, docs and components opened to the GPU grant. The host reads it before running code. | §10.1 |
| Data contract | the components, channels, blob names, symbols and singleton entity it owns; they stay in the Registry when the code goes | §3.2 |
| Systems | registered with a `SystemDesc`: stage, labels, `before`/`after`, declared reads and writes | §9 |
| Cache | private derived state (GPU objects, a side world, lookup tables) kept in the module instance and rebuilt from the Registry on load; code that holds only the Registry reaches it through a `luna_app::Slot` or `ModuleCache` static keyed by the Registry | §3.3 |
| State blobs | optional bytes the module writes to its singleton on unload to continue exactly on load | §3.3 |
| API tables | versioned function tables it provides or uses for per-frame calls | §10.3 |
| Capabilities | JSON operations for agents and tools; at least one, plus one per mutating API entry | §15 |
| Grants | what it may touch beyond its own data | §10.4 |
| Lifecycle | resolve, load, run, unload, reload; faults suspend dependents | §10.6 |

What may differ between modules are three properties, never the contract:

- **Build**. A `static` module is Rust built with the host. A `native` module is a shared library loaded from a file. A `linked` module uses the same host interface and is linked into the binary (§4). A `script` module loads JavaScript at runtime and can use a library for compiled functions or its Rust part (§5).
- **grants**: what the App's policy gives it; native and static code is trusted but still checked at every host and API boundary;
- **restart**: every module can be disabled and enabled live; `native` and `script` modules reload code live; `static` and `linked` modules need a process restart for new code.

A **Plugin** is only a named bundle of modules enabled together (a game, a game mode).

## 2. The rules

| # | Rule | Enforced by |
|---|---|---|
| 1 | Components are POD with a descriptor: `component!` in Rust, a JSON layout descriptor from C and hot modules. No pointers, `String`, `Vec`, `Box`. Variable-size data are blobs; shared data live on their own entity. | `component!` layout asserts; descriptor validation on registration |
| 2 | All observable state is reflected Registry data: components, singleton entities, blobs, channels, symbols, the hierarchy. No Rust resources, no statics except caches. | `crates/luna/tests/paradigm.rs` (no undescribed Registry items); `check_module` |
| 3 | Cross-boundary references are `Entity` values; your private ids (GPU handles, body ids, indices) never leave the module. `0` is none. | review; `luna.registry.get` shows only entities |
| 4 | Every system declares stage, labels and access. Order against other modules uses their exported labels only. | debug access guard; `check_module`; `reload_keeps_system_order` |
| 5 | Caches sync in from change logs and out through their own active lists; nothing scans every entity per frame when nothing changed. | perf gates (`sync_cost.rs`, `luna-ecs/tests/cost.rs`, renderer steady frame) |
| 6 | Events are records in channels; no observers or callbacks across modules. Side effects are intents to a presentation channel. | review; ADR 0005 |
| 7 | Modules meet only through data contracts, API tables and capabilities. A module crate depends on another module crate only through its `contract` feature. | `crates/luna/tests/paradigm.rs` (`cargo metadata` check) |
| 8 | Structural changes go through `Commands`; parallelism is row ranges inside a system. | API shape; determinism tests |
| 9 | Simulation runs in the `Fixed` stage, uses `FixedTime` and the Registry's `Rng`, never the wall clock. | `clippy.toml` disallowed methods in simulation crates; `determinism.rs` |
| 10 | Every feature ships capabilities named `<area>.<verb>` or `<area>.<group>.<verb>` with runnable examples. | `check_capabilities` (`check_capability_ids`) |
| 11 | Host and API surfaces are versioned by addition only. | `abi_append_only.rs`, `check_api_locks`, `header.rs` |

## 3. A static module (Rust)

A crate exposes its data contract and API facades behind feature `contract`, and its systems behind the default feature `module`. Other modules depend on it with `default-features = false, features = ["contract"]`.

```rust
// crates/game-spin/src/lib.rs
use luna_ecs::component;

component! {
    /// Radians per second about the entity's Y axis.
    #[derive(Default)]
    pub struct Spin { pub speed: f32 }
}
pub const LABEL_SPIN: &str = "game.spin.rotate";

/// `q` (xyzw) turned by `a` radians about Y.
pub fn rotate_y(q: [f32; 4], a: f32) -> [f32; 4] {
    let (s, c) = (a * 0.5).sin_cos();
    let [x, y, z, w] = q;
    [x * c - z * s, y * c + w * s, z * c + x * s, w * c - y * s]
}

#[cfg(feature = "module")]
mod module {
    use super::*;
    use luna_app::{App, CapabilityDesc, Effects, Example, Grants, Module, ModuleContext, ModuleError, ModuleManifest};
    use luna_ecs::{CORE, Component, FixedTime, QueryState, Stage, SystemDesc};
    use luna_scene::Transform;                             // luna-scene's `contract` feature
    use serde_json::{Value, json};

    pub struct SpinModule;

    impl Module for SpinModule {
        fn manifest(&self) -> ModuleManifest {
            let m = ModuleManifest::new("game.spin", "0.1.0").requires("luna.scene", "^0.1");
            let grants = Grants { registry_write: vec!["luna.scene".into()], ..Grants::default() };
            ModuleManifest { grants, ..m }                 // Transform is an input of luna.scene
        }

        fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
            let w = ctx.registry();
            w.register::<Spin>();
            let fixed_time = w.register::<FixedTime>();
            let rotate = SystemDesc {
                labels: vec![LABEL_SPIN.into()],
                before: vec!["luna.physics.sync_in".into()],
                reads: vec![fixed_time],                   // the singleton, read beyond the query
                parallel: true,
                ..SystemDesc::new("game.spin.rotate", Stage::Fixed)
            };
            ctx.system(rotate, |w, q: &mut QueryState<(&mut Transform, &Spin)>| {
                let dt = w.find_singleton(CORE).and_then(|c| w.get::<FixedTime>(c)).map_or(0.0, |f| f.dt);
                q.for_each_sys(w, |(mut t, s)| {
                    if s.speed != 0.0 {
                        t.rotation = rotate_y(t.rotation, s.speed * dt as f32);
                    }
                });
            })?;
            ctx.capability(
                CapabilityDesc {
                    summary: "Sets the spin speed of one entity.".into(),
                    input_schema: json!({"type": "object", "required": ["entity", "speed"],
                        "properties": {"entity": {"type": "integer"}, "speed": {"type": "number"}}}),
                    examples: vec![Example::new(json!({"entity": 1, "speed": 2.0}), "spin faster")],
                    ..CapabilityDesc::new("spin.set", Effects::Mutating)
                },
                |app: &mut App, args: Value| { /* write Spin on args["entity"] in app.registry */ Ok(json!({})) },
            )?;
            Ok(())
        }
    }
}
```

- A `&mut Transform` term hands out `Mut<Transform>`, which marks a row only when it is written, so a spin of 0 does not wake the renderer's change log.
- `FixedTime` is a component on the `luna.core` singleton (`luna_ecs::CORE`); singletons are entities, so C, hot modules and agents see the same value. The system declares it in `reads` because it reads it beyond its query.
- `ctx.add_system(stage, name, |registry| ..)` adds an exclusive system instead: the whole Registry, no declared access, no labels; `check_module` allows at most two.
- A cache that code holding only the Registry must reach (capability handlers, API entries, helper functions) is a `static CACHE: luna_app::Slot<T>`: `load` calls `CACHE.own(registry, value)` and keeps the returned `SlotOwner` in the module instance; `CACHE.read(registry)`, `write`, `take` and `put` reach it while the owner lives, and dropping the owner on unload drops the cache. `luna_app::ModuleCache<T>` does the same for an `Arc<T>` the module already holds. The Registry has no typed resource map.
- The system is in `Fixed` because it changes simulated state; a camera follow would go in `Update`.

## 4. The same module as a hot module

A hot module depends only on `luna-abi`, builds as a native `cdylib` and an `rlib` (so an App can link it in, as the web build does), and ships a manifest next to the file:

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib", "rlib"]

[features]
linked = []                         # no unmangled exports, for linking it natively beside others
```

```toml
# luna.module, next to libspin.so
[module]
name = "game.spin"
version = "0.1.0"
abi = "2.0"
library = "spin"
grants.registry_write = ["luna.scene"]

[requires]
"luna.scene" = "^0.1"
# registers luna-ecs::FixedTime, which the system reads
"luna.logic" = "^0.1"
```

The manifest holds only what is read before the module's code runs and is not said by code. What `load` registers (components, channels, blobs, system labels) is not listed: the host records it as the module's `owned` data, which `module.list` shows.

```rust
// build.rs: the manifest's JSON form, which luna_module! embeds; where the module is linked
// (the web build), no TOML is read
fn main() {
    luna_abi::docs::embed_files(&["docs"]);
    luna_data::build::json("luna.module");
}
```

```rust
use std::sync::atomic::{AtomicU32, Ordering};
use luna_abi::{Chunk, Field, Host, HotModule, Query, System, Term, status};

#[repr(C)] #[derive(Clone, Copy)] struct SpinRow { speed: f32 }   // layout of spin::Spin
#[repr(C)] #[derive(Clone, Copy)]                                   // layout of luna-scene::Transform
struct TransformRow { translation: [f32; 3], rotation: [f32; 4], scale: [f32; 3] }
#[repr(C)] #[derive(Clone, Copy, Default)]                          // layout of luna-ecs::FixedTime
struct FixedTimeRow { dt: f64, step: u64, accumulator: f64, alpha: f64, max_steps_per_frame: u32,
                      dropped: u64, resimulating: bool, paused: bool }
struct Spin;                                                        // no fields: no state outside the Registry
static FIXED_TIME: AtomicU32 = AtomicU32::new(0);                  // a component id, not state

impl HotModule for Spin {
    fn load(host: Host) -> Result<(), i32> {
        let speed = Field { name: "speed", offset: 0, kind: "f32", count: 1 };
        host.register_component(&luna_abi::component_json("spin::Spin", 4, 4, &[speed]))?;
        FIXED_TIME.store(host.component_id("luna-ecs::FixedTime")?, Ordering::Relaxed);
        let system = System {
            name: "game.spin.rotate",
            stage: "fixed",
            labels: &["game.spin.rotate"],
            before: &["luna.physics.sync_in"],
            query: Query {
                terms: &[Term::WriteMarked("luna-scene::Transform"), Term::Read("spin::Spin")],
                ..Default::default()
            },
            reads: &["luna-ecs::FixedTime"],
            ..Default::default()
        };
        host.register_system(&system.to_json(), 0)
    }

    fn run_chunk(_system: u32, chunk: Chunk<'_>) -> Result<(), i32> {
        let host = chunk.host;
        let mut time = FixedTimeRow::default();
        // SAFETY: FixedTimeRow is plain data of the component's size.
        let bytes = unsafe { std::slice::from_raw_parts_mut(&mut time as *mut _ as *mut u8, size_of::<FixedTimeRow>()) };
        host.get(host.find_singleton("luna.core")?, FIXED_TIME.load(Ordering::Relaxed), bytes)?;
        // SAFETY: the query is (Transform, Spin), laid out as these rows.
        let (t, s) = unsafe { (chunk.column_mut::<TransformRow>(0), chunk.column::<SpinRow>(1)) };
        for row in 0..chunk.len() {
            if s[row].speed != 0.0 {
                t[row].rotation = rotate_y(t[row].rotation, s[row].speed * time.dt as f32); // as in §3
                chunk.mark_changed(row)?;
            }
        }
        Ok(())
    }

    fn invoke(_capability: u32, _host: Host, _args: &str) -> Result<(), i32> {
        Err(status::NOT_FOUND)                                      // no capabilities in this sketch
    }
}
luna_abi::luna_module!(
    Spin,
    manifest = "luna.module",
    doc_files = luna_abi::embedded_docs!()
);
```

- `Spin`'s docs are `docs/component/Spin.md`: TOML front matter between `+++` lines (`id = "spin::Spin"`, `summary`), its details and `## Example:` sections; its fields and their types come from the component as registered. The crate's `build.rs` lists the docs directory's Markdown files with `luna_abi::docs::embed_files(&["docs"])` (`luna-abi` and `luna-data` as build-dependencies), which `doc_files` embeds for a linked build; a loaded library's docs are read from the directory its manifest's `docs` names.

- Load with `app.load_hot_module("libspin.so")` or `module.load`, or put `luna.module` and the library in a directory below one of the project's `module_dirs` and the runner loads it (`luna::run_project`); reload with `module.reload`. The `Spin` rows stay in the Registry across reloads; if the new build changes the `Spin` layout, rows migrate by field name.
- Reading another entity, a declared singleton, a channel or a blob is allowed inside `run_chunk` for declared data. Writes beyond the query go through deferred commands.
- A panic or a negative status faults the module; the engine keeps running and its dependents are suspended.
- On the web nothing loads a library: the App links the crate in and lists it in its wasm entry, `project.run(&game, &[spin::linked()])` (`luna::Project::run`), dependencies first (the demo's list is `examples/demo/src/web.rs`). `linked()`, generated by `luna_module!`, carries the manifest, the docs and the entry points; the module then runs through the same host and checks, with `build = "linked"`. Natively, `app.add_linked_module(spin::linked())` does the same, with the crate's `linked` feature on when two linked modules share a binary.

- **In a game.** A game names its static modules in its `luna.project` (`modules = ["luna.scene", …, "game.spin"]`) and gives the runner the ones the engine does not link: `luna::run_project("luna.project", &[("game.spin", &|app| app.add_module(SpinModule))])`. A `[singleton."game.spin"]` table of the project sets the module's settings each time it loads.

## 5. From C, and as a script module

```c
luna_module_begin_manifest(app, "{\"module\":{\"name\":\"game.spin\",\"version\":\"0.1.0\",\"abi\":\"2.0\","
                       "\"grants\":{\"registry_write\":[\"luna.scene\"]}},\"requires\":{\"luna.scene\":\"^0.1\"}}", len);
luna_component_register(app, spin_desc_json, len, &spin_id);
luna_system_register(app, system_desc_json, len, spin_chunk, NULL, &spin_sys);   /* same system JSON as hot modules */
luna_capability_register(app, cap_json, len, spin_set, NULL);
luna_module_end(app);
```

- A C system's chunk callback gets the same `LunaChunk` as a hot module; a non-zero status faults the module.
- A script host is a module whose scripts are child modules registered the same way, each with its own manifest and grants (paradigm §14).

The JavaScript version lives in `crates/luna-script/examples/guide/`. Its `luna.module` names
`script = "spin.js"`. The script registers its component and system, which reads and writes
columns through typed views. [Scripting guide](scripting.md)

```js
/** Radians per second about the entity's Y axis. */
export const Spin = component("game.spin::Spin", { speed: f32 });

export function load() {
  system({
    name: "game.spin.rotate", stage: "fixed", labels: ["game.spin.rotate"],
    query: { read: [Spin], writeMarked: [Transform] },
    parallel: true,
```

- `luna_script::load(&mut app, "luna.module")` or `script.load` adds the module. The runner discovers it under the project's `module_dirs`. Use `module.reload` to reload its code live.
- Native script modules run on V8. Set `ScriptSettings.trust = 1` to apply the manifest's time and heap limits to native modules. The web build runs trusted modules in the browser's JavaScript engine.
- Declarations are literal values (contracts, system descriptors, tables, capabilities) and callbacks touch data only through views and API wrappers (scripting §12).
- **Determinism.** Time, randomness and the collector are gone from a script's globals (`Date`, `Math.random`, … throw). The transcendental `Math` functions differ between engines; a manifest with `determinism = "platform"` gets `luna.math`'s for `Math` (the Rust `libm`, the same bits everywhere) and its `**` and `**=` fail the load (use `Math.pow`).
- **No async callbacks on the web.** The browser runs promises only after the frame, so there a `load`, `run`, capability or API entry that returns a promise faults the module. Write callbacks as plain functions.
- A script system with `parallel: true` runs its chunks on the job pool natively, each worker thread on its own replica of the script module: its own context with its own module-level variables. So a parallel `run` writes nothing at module level (a counter or cache there would differ per thread and per thread count); what it keeps goes into components. A replica runs the module's `load` again and must register the same things in the same order, so `load` depends on nothing but its own source. On the web, parallel systems run serially.

### 5.1 Rust and JavaScript in one module

A mixed module shares a manifest, data contract and fault scope between Rust and JavaScript.
The build script compiles JavaScript against the Rust part. `luna_module!` puts both parts under
one entry table. The `luna-example-armor` crate provides `game.armor`.

```text
examples/mixed/armor/
  Cargo.toml     crate-type cdylib + rlib, feature linked, luna-abi, luna-js-rt, build-dependency luna-js2rs
  build.rs       luna_js2rs::build("luna.module"), which also writes the manifest's JSON form
  luna.module    the manifest with script = "armor.js"
  armor.js       the script entry file, with tests in armor.test.js
  src/lib.rs     the Rust part: layout! components, its load, luna_module!
  src/script.rs  the Rust functions JavaScript calls and the JavaScript exports Rust calls
```

```rust
// build.rs
fn main() {
    if let Err(why) = luna_js2rs::build("luna.module") {
        panic!("{why}");
    }
}
```

```rust
// src/lib.rs
luna_abi::layout! {
    /// An entity's armor: it takes `reduction` of each hit off, at most what the script
    /// part's `absorbed` allows.
    pub struct Armor = "game.armor::Armor" { reduction: f32 }
}

luna_abi::layout! {
    /// The health an entity regains per second.
    pub struct Regen = "game.armor::Regen" { per_second: f32 }
}

pub mod script;

/// The Rust part's system: regains health.
const REGEN: u32 = 0;

/// The Rust part's load and its system.
pub struct ArmorRust;

impl luna_abi::HotModule for ArmorRust {
    fn load(host: luna_abi::Host) -> Result<(), i32> {
        host.register_component(&Armor::descriptor())?;
        host.register_component(&Regen::descriptor())?;
        // The script part's `Health`, which the system writes, registered as it registers it.
        host.register_component(&ts::Health::descriptor())?;
        let regen = luna_abi::System {
            name: "game.armor.regen",
            stage: "fixed",
            query: luna_abi::Query {
                terms: &[
                    luna_abi::Term::Read(Regen::NAME),
                    luna_abi::Term::Write(ts::Health::NAME),
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        host.register_system(&regen.to_json(), REGEN)?;
        Ok(())
    }

    fn run_chunk(system: u32, chunk: luna_abi::Chunk<'_>) -> Result<(), i32> {
        if system != REGEN {
            return Err(luna_abi::status::NOT_FOUND);
        }
        let (dt, _) = chunk.host.chunk_time()?;
        // SAFETY: the query is (`Regen`, `Health`), read and written.
        let (regen, health) =
            unsafe { (chunk.column::<Regen>(0), chunk.column_mut::<ts::Health>(1)) };
        for (h, r) in health.iter_mut().zip(regen) {
            h.current += r.per_second * dt as f32;
        }
        Ok(())
    }

    fn invoke(_: u32, _: luna_abi::Host, _: &str) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }
}

luna_abi::luna_module!(ArmorRust, manifest = "luna.module", script = "armor.js");
```

```rust
// src/script.rs
use luna_abi::{Host, status};

use crate::{Armor, ts};

luna_abi::script_exports! {
    /// The share of a hit armor of `reduction` takes off: at most 0.9.
    fn absorbed(reduction: f64) -> f64;
}

/// The damage a hit of `amount` does through `armor`: `amount` less the share of it that the
/// script part's `absorbed` says the armor takes off. A negative or non-finite `amount` is
/// `INVALID`.
pub fn mitigate(host: Host, armor: Armor, amount: f32) -> Result<f32, i32> {
    if !(amount.is_finite() && amount >= 0.0) {
        return Err(status::INVALID);
    }
    let share = ts::absorbed(host, f64::from(armor.reduction))?;
    Ok(amount * (1.0 - share as f32))
}
```

`armor.js` imports the Rust part and exports the function Rust calls.

```js
import { Armor, mitigate } from "game.armor/rust";

/** An entity's health; never below zero. */
export const Health = component("game.armor::Health", { current: f32 });
/** The damage an entity takes at the next update, before its armor; 0 once taken. */
export const Hit = component("game.armor::Hit", { amount: f32 });

/** The share of a hit armor of `reduction` takes off: at most 0.9. The Rust part's `mitigate`
 *  calls it, so the tuning stays with the gameplay. */
export function absorbed(reduction) {
  return Math.min(Math.max(reduction, 0), 0.9);
}
```

The script system reads the Rust component through the handle and calls the Rust function.

```js
      const armor = chunk.read(Armor), health = chunk.write(Health), hit = chunk.write(Hit);
      for (let i = 0; i < chunk.len; i++) {
        const amount = hit.amount(i);
        if (amount === 0) continue;
        const taken = mitigate({ reduction: armor.reduction(i) }, amount);
        health.setCurrent(i, Math.max(0, health.current(i) - taken));
        hit.setAmount(i, 0);
      }
```

- Rust loads first and registers its components, channels, systems, capabilities and API tables. Its systems run from the library in both forms. Register a component defined in JavaScript with its generated `ts::<Name>::descriptor()`. Rebuild the library after changing the layout.
- `layout!` declares a Rust component as a `#[repr(C)]` struct of scalars with its `NAME` and `descriptor()`. JavaScript imports its handle from `"<module>/rust"` and passes the corresponding record to Rust.
- Expose Rust functions to JavaScript with `pub fn` in `src/script.rs`. Parameters and results can be `f64`, `f32`, `i32`, `u32`, `bool` and `layout!` structs. An optional first `luna_abi::Host` represents the current call. A failing `Result<T, i32>` throws that status in JavaScript. Compiled functions call Rust directly. Interpreted functions call through a binding generated by the host.
- Declare JavaScript functions called from Rust with `luna_abi::script_exports!` in `src/script.rs`. Each needs a matching `export function` in the entry file. The declaration accepts `f64`, `bool` and `luna_js_rt::Entity`, or `()` for a void result. The compiler gives Rust a `crate::ts::<name>(host, …)` wrapper that returns a `Result`. It calls the compiled body or enters the script engine for the interpreted body. An interpreted body that returns the wrong type faults at its `return`. If a result is required and the body ends without returning, the fault points to its closing brace.
- Both parts can register the same component layout. Different layouts produce `CONFLICT`. A failed reload leaves the existing rows intact. `module.list` shows both parts' registrations under the module's name.
- A fault in either part suspends the module's dependents. `module.reload` reloads both parts and migrates changed layouts by field name. Watching also reloads a trusted module when its library file changes. A call can nest between the module's Rust and JavaScript parts up to the runtime's depth and stack limits. Exceeding either limit produces `LIMIT`. Reentering an active module through a different module produces `WRONG_PHASE`.
- The build respects `#[cfg]` and `#[cfg_attr]` on a `layout!` declaration or a function in `src/script.rs` for the target and features the build script sees. Unsupported conditions, such as `test`, and conditions on individual layout fields produce build errors.
- **Running it.** The App names the crate's library for the module before it loads, and the manifest loads as for any script module:

```rust
luna_script::add_library(&mut app, "game.armor", Library::Linked(luna_example_armor::linked()));
luna_script::load(&mut app, "examples/mixed/armor/luna.module")?;
```

  After `add_library`, call `luna_script::set_form(&mut app, "game.armor", Form::Interpreted)` to run its JavaScript in the script engine and its Rust part from the library. The loader reports an error if the Rust part cannot load. `luna_script::declarations` provides `game.armor/rust.d.ts` for editors.
- `luna_script::testing::check_mixed_module(make_app, dir, luna_example_armor::linked())` runs the module's checks and `*.test.js` tests in both forms and compares their hashes.

## 6. API tables

Use capabilities for agents and tools (JSON, between frames). Use API tables for per-frame calls.

- **Declare**: `luna_app::api!` over `component!` records (`luna_abi::api!` over `record!` or `layout!` structs in a hot module; `api()` over `record()`s in a script module, scripting §7). Entries are numbered from 0 in order, since an entry's index is its id, and each says its `since`, its thread class (`chunk`, `exclusive` or `any`), its statuses and, once deprecated, `#[deprecated(note = "…")]`. The macro generates `NAME`, a typed call per entry and `table()`, the description: sizes and offsets are the compiler's. Doc comments are for readers of the code.

```rust
luna_app::api! {
    pub mod nav = "game.nav.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, NOT_FOUND)]
            fn path(PathQuery) -> PathResult;
    }
}
```

- **Provide**: add the table to `provides.apis` (`provides.apis = { "game.nav.v1" = 0 }`, the table's name to its minor) and pass `table()` and the entries' implementation to `ctx.provide` (a hot module passes `table()`'s JSON to `provide_api`; a C module's description is JSON it writes itself). Entries are append-only: a test calls `luna_app::testing::check_api_locks(make_app, module, dir)`, which compares every table the module provides with its lock `api/<name>.lock.json` and, run with `LUNA_UPDATE_LOCKS=1` at a release, writes the locks. Each entry's docs are `docs/api/<name>/<entry>.md` in your docs directory: front matter (`id = "<name>.<entry>"`, `summary`), its details and examples, and, where they help, `## Params` and `## Returns` items for the input and output records' fields and `## Errors` items for its statuses. The fields, their types, the statuses, `since` and the deprecation come from the declaration; `check_docs` names the file a missing entry needs.

```rust
ctx.provide(nav::table(), |call: &mut ApiCall| match call.entry {
    0 => match call.input::<PathQuery>() {
        Ok(q) => {
            let found = find_path(call.registry.read(), &q);
            call.output(&found)
        }
        Err(s) => s,
    },
    _ => luna_abi::status::NOT_FOUND,
})?;
```

- **Use**: list it in `uses.apis`; the provider becomes a dependency. Rust takes a handle at load and calls through the provider's `api!` declaration, or one of its own; hot modules call `use_api` at load and `api_call` with the handle; C calls `luna_api_call` by name:

```rust
let api = ctx.api(nav::NAME)?;                          // in load
let found = nav::path(&api, &*registry, &query)?;           // in a system: &Registry, or &mut Registry
```

A `chunk`-class entry may be called from a parallel chunk; an `exclusive` one only with the whole Registry (exclusive systems, capability handlers, C, a hot module's `invoke`), else `WRONG_PHASE`.

## 7. Capabilities

- Id: `<area>.<verb>` or `<area>.<group>.<verb>`, `area` = the module's short name, `verb` from the list in paradigm §15.2 (`get`, `list`, `find`, `set`, `create`, `remove`, `spawn`, `step`, `import`, `press`, `stats`, …).
- Required: `summary` (≤ 120 chars), `input_schema`, `effects` (`read_only`, `mutating`, `destructive`), 1–3 runnable `examples`. The descriptor is the capability's doc entry: its `title`, `summary`, `description`, English `keywords`, input schema, examples (their notes as titles) and `docs` are what `docs.get` serves, and its translation goes in the table of the docs directory your manifest names. Read-only capabilities must not block on the GPU.
- Plain data edits and API entries need no capability: agents reach every reflected item through `luna.registry` and every entry through `luna.api(name)` in `script.eval`. Give your components, channels and API entries doc files, with `eval` examples instead. Add a capability only for what eval cannot do from inside the invoke boundary (a readback, simulated input, files, the operating system; paradigm §15.1).
- Errors use the one status table (paradigm §15.3); `INVALID` reaches agents as JSON-RPC −32602.

## 8. Extension points

| Subsystem | How a module extends it | Grant |
|---|---|---|
| Renderer | spawn `GpuBuffer` / `GpuTexture` entities and `RenderPass` entities (WGSL blob) in a named slot: `simulate`, `after_gbuffer`, `after_lighting`, `post_process`, `overlay`, `ui` | `gpu` |
| Physics | read `ContactEvent` / `TriggerEvent` channels (opt-in flag on `RigidBody`); pair and material rules on the `luna.physics` singleton; queries through `luna.physics.query.v1` | `registry_write = ["luna.physics"]` to configure |
| UI | spawn a `UiKindDef` entity for a new widget kind; draw through the `draw` blob; `UiMaterial` WGSL; react to `luna-ui::UiEvent` | `send = ["luna-ui::UiEvent"]` to emit UI events |
| Assets | register an importer table with `luna.assets.importer.v2` for file extensions, with a version, a settings component and an optional dependency `scan` | `io_read` |
| Input | spawn `ActionSet` and `Action` entities | — |

## 9. Lifecycle, reload and faults

| Event | What happens | What you write |
|---|---|---|
| load | host links the code | register the contract, systems, capabilities, APIs; rebuild the cache from the Registry; read your state blob if present (`luna_app::state_blob(registry, name, blob)`; `ctx.singleton()` is your singleton entity) |
| unload | dependents suspended first; systems, capabilities and APIs removed | optionally write a state blob to your singleton (`luna_app::set_state_blob(registry, name, blob, bytes)`); drop the cache |
| reload | dependents unloaded, you reload, owned layouts migrate by field name, dependents reloaded | nothing extra if `load` rebuilds from the Registry |
| fault | panic, trap, error status, limit or access violation: your remaining systems that frame are skipped, you are unloaded after it, dependents suspended | — |

Requests to enable, disable or reload modules are applied after the frame, at the invoke boundary.

## 10. Testing a module

- Test through a headless App: spawn entities, `app.update()` (one fixed step per update when no platform writes `Time`), read components and channels.
- `luna_app::testing::check_module(|| make_app(), "game.spin")`: name and semver version, enabled after `make_app`, at most two exclusive systems.
- Put `*.test.js` files beside the manifest or entry. Each `test_*` export gets `t` with `registry`, `invoke`, `api`, `update(n)`, `fixed(n)`, `assert` and `equal`. `luna_script::testing::check_script_module(make_app, dir)` runs module, docs, capability and script tests on the build's JavaScript engine and reports the source location of a failure. It compares the interpreted and compiled results, including snapshot hashes, events and faults. The `orbit.test.js` example pins a snapshot hash for `determinism = "platform"`. [Script tests](scripting.md#13-tests)
- `check_capabilities(|| make_app(), "game.spin")`: ids, schemas and every example run against a fresh App.
- Run tests in debug: the access guard faults a system that touches undeclared data.
- Reload: `reload_keeps_system_order`-style tests that disable and enable your module and compare `schedule.list`.
- Determinism, if your module declares `threads`: run N fixed steps with a 1-thread and an 8-thread pool and compare Registry snapshots (`Registry::snapshot`, the bytes `ecs.snapshot.save` saves):

```rust
#[test]
fn spin_is_identical_for_any_thread_count() {
    let snapshot = |threads| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| { let mut app = make_app(); app.run_fixed(600); app.registry.snapshot(false) })
    };
    assert!(snapshot(1) == snapshot(8));
}
```

- Rendering features: render offscreen and read pixels, or assert on `render.stats` and upload counters.
