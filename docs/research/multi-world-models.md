# Research: the simplest multi-World model

> **Outcome:** luna keeps one World. Replay will be a future module on one World (ADR 0026). This research stays as the reference for that decision.

This research serves #208 under map #206. The question: what is the simplest multi-World model for luna that still meets its goals? The goals are several independent simulations in one App, the same gameplay and script code in each of them, and room for a later replay World. That replay World runs beside the live one, is re-simulated from a recording and is drawn in a viewport. The first design (#207, branch `worktree-agent-abeb075c1a8fa0af7`, `docs/design/worlds.md`) made every World a peer. The human found it too complex ("多world还是太复杂了，有没有更好的设计方案"). This document treats it as candidate 1, develops three other candidates as seriously, measures what each one touches in this repo, and recommends one.

Notes: researched 2026-11-10. The prior-art citations build on the #207 research (`docs/research/multi-world.md` on that branch). Its sources are Bevy 0.20.1, Flecs 4.2.0, Unity Entities 1.3, Unreal 5.8.4 and Godot 4 stable. Bevy's `SubApp` and Quantum's replay page were checked again for this document. Unreal source links need a GitHub account linked to an Epic account. The counts in §5 come from `research/multi-world-models/scripts/measure.sh` at commit `a8884c5f`. The prototype and its numbers are in `research/multi-world-models/` (§7).

---

## TL;DR

- **Recommendation: child Worlds (candidate 4).** The App stays exactly what it is: one World, one schedule, its modules and its capabilities. Every extra World is **a whole `App` of its own, owned by an entity of the host World** that holds `luna-app::ChildWorld`. A child's modules come from a named **kind**, for example `replay = [luna.scene, luna.logic, luna.physics, game.combat]`. The host steps its children inside its own frame, and the entity is the child's handle on every surface. This is the shape of Bevy's `SubApp`, which is "a secondary application with its own World" and its own plugin registry. It is also the shape of Quantum's "auxiliary QuantumRunner" for kill-cams and Overwatch's second "replay admin".
- **It changes no module.** A module is written exactly as today and installed into each App that loads it. Its cache, its `ModuleCache` slots, its hot-module statics (one shadow copy per load) and its script globals are per App already. That is why the prototype runs the same Rust module and the same TypeScript script module (`example.counter_js`) in a host and in a child with **no change to any engine crate**.
- **Measured cost.** About 2,119 uses of `app.world` stay as they are, and no C signature changes: one C function is added and ABI 2 stays append-only. There is no hot-ABI change, no MCP change and no `m.install`. The work is 3 slices: child Worlds in the core, the renderer drawing a child into a texture, and the C function, assets and docs. Candidate 1 is 10 slices and changes 131 C signatures.
- **The prototype settled four doubts.** First, child Apps nest and step inside the host's frame, which costs 0.40 µs per idle child. Second, a child cloned from the host continues bit-exactly, with the same entity ids, when it runs the same modules. Third, a host snapshot holds its children as blobs, so a save game can hold a replay World. Fourth, a script module and `script.eval` run unchanged in a child.
- **A finding for replay, which holds for every model.** A re-simulation matches its source only when both spawn the same entities in the same order. In the prototype, a presentation module in the source (a UI toast) shifted one entity id, and a simulation-only clone diverged at the very next step. Replay will need either the same spawning modules in the replay World or a separate allocator range for presentation spawns (§8.9, Question 6).
- **Why the others lose.** Peer Worlds (1) rebuild the module host around definitions and installs and put a World id on every surface. Sub-Worlds inside one App's host (2) inherit most of that work, because modules then have one definition and many installs. Realms in one World (3) share one entity allocator and one clock between live and replay, which breaks deterministic replay by construction. Unreal needed an "experimental" pre-duplication hook to do it at all.

---

## 1. What the goals require

From #206 and #208, the fit list each model is checked against (§6):

| Goal | Requirement on the mechanism |
|---|---|
| Several independent simulations in one App | each has its own entities, time, fixed step, randomness, schedule and module state; Worlds are created and destroyed at run time |
| The same gameplay and script code in each | a module runs unchanged in any World; nothing a module keeps leaks between Worlds |
| Future replay: a kill-cam beside the live World | create a World from the live World's state with the **same entity ids**, run it beside the live one |
| Future replay: full re-simulation from a recording | a World whose only input is a recorded `StepInput` stream, stepped at its own pace |
| Future replay: rewind and step | restore a keyframe into the replay World, then step by hand |
| Determinism and snapshots | a World's results depend only on its own data, input and seed; a save game can hold a replay World |
| Rendering one World inside another's viewport | a texture showing World B, usable by World A's camera or UI sub-viewport |
| Assets | a World that draws or simulates an asset can reach it; no copy per snapshot if it can be avoided |
| Agents and `script.eval` | agents list Worlds and act on any of them; eval runs against a chosen World |
| Script authoring map #204 | the module registry design knows what is per World |

---

## 2. luna as built: facts every model works with

These facts decide most of the comparison. Each is checked in the code at `a8884c5f`.

1. **An `App` already is "a World plus everything that runs it".** `App { world, schedule, modules, capabilities, apis, docs, requests }` (`crates/luna-app/src/app.rs`), and `App::update` runs the schedule, unloads faults and runs the invoke boundary. Everything a World needs to run lives in the App.
2. **Many Apps per process already work.** Every test creates its own App, and `cargo test` runs them on parallel threads in one process. Engine statics that hold module state are `ModuleCache`/`Slot` maps keyed by `World::id()` (18 statics, §5). That id is unique for the process and never reused (`NEXT_WORLD_ID`, `crates/luna-ecs/src/world.rs`). The C state table `STATES` is keyed the same way (`crates/luna-capi/src/module.rs`). The remaining process-wide statics are constants, test counters or one-per-process host objects: the V8 platform `Once`, the web socket of the agent link and the hot host table.
3. **`LunaApp*` is a pointer to an `App`.** `luna_app_create` returns `Box::into_raw(Box::new(App::new()))` (`crates/luna-capi/src/lib.rs`). Any `App` with a stable address can be handed to C, and all 131 C functions that take `LunaApp*` work on it.
4. **Native hot modules get a shadow copy per load** (`shadow_copy` in `crates/luna-app/src/hot/native.rs`, numbered by a process counter). Two Apps loading the same `cdylib` get two copies and so two sets of statics. Linked modules (`build = "linked"`, the web build) share one copy.
5. **The script host is a module of each App.** `luna.script` owns its engines and evaluates each script module in that App's contexts (`crates/luna-script`). Two Apps evaluate a script module twice and share nothing.
6. **Snapshots restore exactly.** `World::restore` keeps entity ids, symbol ids and the allocator's free order, and it matches components by name, keeping the target World's component ids (`crates/luna-ecs/src/snapshot.rs`). So a snapshot of World A restored into World B's running App continues with A's ids, and B's module caches stay valid.
7. **The renderer draws one World.** Its cache `Gpu` (`crates/luna-renderer/src/gpu.rs`) has 51 fields. About 35 of them hold state derived from one World: instances, mesh and material slots keyed by `Entity`, lights, the main view, camera targets, slots, and the UI and debug frames. The other 16 are the device, pipelines, surfaces and counters. A camera with `target` renders into a `GpuTexture` of its own World (`Camera` in `crates/luna-renderer/src/lib.rs`), and the UI's `UiSubViewportHost` shows a `GpuTexture` root inside a node (`crates/luna-ui/src/widgets/subviewport.rs`).
8. **Assets are entities in the World** (ADR 0021). The asset database `Database` keeps project-wide parts (root, index, importers, mounts) beside per-World parts (`loaded: HashMap<u64, Entity>`, `used`, `watched`) (`crates/luna-scene/src/database.rs`).
9. **Agents reach the App through four static MCP tools** (ADR 0003). Capabilities run at the invoke boundary with `&mut App` (`ModuleContext::capability`).

Facts 1 to 5 together mean that **a second App is a second World with no engine change**. The question becomes how Apps relate, not how one App holds several Worlds.

---

## 3. Prior art, by model

Each engine maps to one of the four models. The details below are from primary sources. Most were cited in the #207 research and re-read for this question.

| Model | Prior art | What it shows |
|---|---|---|
| 1. Peer Worlds in one App | **Unity Entities**: "Multiple Worlds may exist concurrently in the same application, but they are isolated from each other". `World.All` lists them, each World has its own `Time`, `Update()` and systems (`World.CreateSystem<T>` creates an instance "in this World") ([World API](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.World.html)). A custom bootstrap must add each World's update to the player loop ([Worlds concepts](https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/concepts-worlds.html)). **Unreal's `FWorldContext`**: "another track of progression for worlds to live on". Outside code "should not keep pointers" to contexts and passes a `UWorld*` that the engine resolves ([Engine.h L328-349](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L328-L349)). | Peers need a world argument on every engine entry point (Unreal's world context objects) or a bootstrap per World (Unity). |
| 2. Main World plus sub-Worlds inside one host | **Bevy's render world and extraction**: the main App's world is temporarily moved into the render sub-world as `MainWorld` while `ExtractSchedule` runs ([extract_plugin.rs L99-150](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_extract/src/extract_plugin.rs#L99-L150)). Entities are linked across the two by `MainEntity`/`SubEntity` ([sync_world.rs L1-60](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_extract/src/sync_world.rs#L1-L60)). | A sub-world fed by the main one works when it is a *derived* view. luna rejected a second render world (paradigm §1). |
| 3. Realms in one World | **Unreal's duplicated level collections** for kill-cams. `DynamicSourceLevels` keep ticking hidden, `DynamicDuplicatedLevels` play the replay, and `StaticLevels` are shared "in order to save memory" ([DemoNetDriver and Streamers](https://dev.epicgames.com/documentation/unreal-engine/demonetdriver-and-streamers-in-unreal-engine)). Each `FLevelCollection` carries its own `GameState`, `NetDriver` and `DemoNetDriver` ([World.h L631-700](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/World.h#L631-L700)). The opt-in is still `Experimental_ShouldPreDuplicateMap`, because "it's not safe to copy the dynamic levels once they've been fully initialized" ([Engine.h L3201-3207](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L3201-L3207)). **Godot**: one scene tree, partitioned into `World3D`s, each "a physics space, a visual scenario, and a sound space" ([World3D](https://docs.godotengine.org/en/stable/classes/class_world3d.html)). A `Viewport` with `own_world_3d` "will use a unique copy of the World3D" ([Viewport](https://docs.godotengine.org/en/stable/classes/class_viewport.html)). | Two simulations in one object space are possible, but every subsystem must carry the partition, and duplicating a running partition is fragile. |
| 4. Child Apps, each a whole runner | **Bevy `SubApp`**: "A secondary application with its own World. These can run independently of each other." It has its own `plugin_registry`, its own `update_schedule` and an optional `extract: Box<dyn FnMut(&mut World, &mut World) + Send>` ([sub_app.rs L19-82](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/sub_app.rs#L19-L82); line numbers approximate). The App owns them in `SubApps { main, sub_apps: HashMap<InternedAppLabel, SubApp> }`, and `SubApps::update` runs the main schedule, then `extract` and `update` for each sub-app ([sub_app.rs L555-593](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/sub_app.rs#L555-L593)). **Photon Quantum** instant replays run "in an auxiliary QuantumRunner, and then gets back to the default runner once the instant replay is over". A replay "can also be used to start a second simulation that is slightly in the past", for a kill-cam ([Replay](https://doc.photonengine.com/quantum/current/manual/replay)). **Overwatch**: "you add a second pristine ECS world one for the live game and one for the replay … spin up … the replay admin and give it that network stream as if it came off the wire" ([GDC 2017, 11:07-11:54](https://www.youtube.com/watch?v=W3aieHjyNvw&t=667s)). **Unreal PIE**: a game instance is the "high-level manager object for an instance of the running game … Running in PIE (play-in-editor) will generate one of these per PIE instance" ([GameInstance.h L143-148](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/GameInstance.h#L143-L148)). **Flecs**: "Applications can have multiple worlds … Worlds are isolated from each other, and can have separate sets of systems, components, modules" ([flecs.h L418-441](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs.h#L418-L441)). | Every engine that runs a replay *as a second simulation* (Quantum, Overwatch) runs a second whole runner, not a partition. Bevy's own gaps are in its fixed order ("sub-apps run one by one after the main app finished ticking", [#18884](https://github.com/bevyengine/bevy/issues/18884)) and in world cloning ([#16559](https://github.com/bevyengine/bevy/issues/16559)). luna can avoid both: children step inside the host's frame, and exact restore clones a World with its ids. |

Two more lessons carry over from the #207 research. Overwatch's refactor broke "all these call sites where we had these globally accessed systems". The fix was singleton components ([12:02-12:41](https://www.youtube.com/watch?v=W3aieHjyNvw&t=722s)), and luna already keeps module state on singletons. Quantum's replay needs "the same game and Quantum libraries", the asset database, the session configs and the input history ([Replay](https://doc.photonengine.com/quantum/current/manual/replay)). That is what a luna replay must record: the module set, the asset content, the start snapshot and the `StepInput` log.

---

## 4. The candidates

Each candidate below gives its rules, its Rust API, one example and where it breaks.

### 4.1 Candidate 1: peer Worlds (the #207 design)

**Rules** (`docs/design/worlds.md` on branch `worktree-agent-abeb075c1a8fa0af7`, §0):

1. An App holds any number of Worlds plus one **App World** for services.
2. `WorldId` names a World. `Entity` stays World-local.
3. A module is **defined** once per App and **installed** into Worlds. Each install has its own instance.
4. The manifest gains `scope = world | app | both`. `both` modules (platform, renderer, assets) have an App part and a per-World part, and tell them apart with `ctx.is_app_world()`.
5. Installs share nothing except a service's *definition cache*.
6. Every surface names its World: capabilities, eval, MCP, 131 C functions (ABI 3) and the hot ABI (`instance_set`/`instance`).
7. The frame runs the App World's `First`, each World's whole schedule, the rest of the App World, then one boundary.
8. Worlds run per frame or by hand, can be cloned, and share asset bytes through `Arc` blobs in `luna-ecs`.

**Rust API:**

```rust
impl App {
    pub fn define<M: Module>(&mut self, make: impl Fn() -> M + Send + Sync + 'static) -> Result<(), ModuleError>;
    pub fn create_world(&mut self, desc: WorldDesc) -> Result<WorldId, ModuleError>;
    pub fn install(&mut self, world: WorldId, name: &str) -> Result<(), ModuleError>;
    pub fn clone_world(&mut self, from: WorldId, desc: WorldDesc) -> Result<WorldId, ModuleError>;
    pub fn invoke(&mut self, world: WorldId, id: &str, args: Value) -> Result<Value, CapError>;
}
// App: Index<WorldId>; app.world is gone.
```

**Example:**

```rust
let mut app = App::new();
app.define(|| SceneModule)?;
app.define(CombatModule::default)?;
let main = app.create_world(WorldDesc::new("main"))?;
app.install(main, "luna.scene")?;
app.install(main, "game.combat")?;
app[main].spawn((Health { current: 100.0, max: 100.0 },));
let replay = app.clone_world(main, WorldDesc::new("replay").run(Run::Manual))?;
```

**Where it breaks:** nothing in the fit list. Its weakness is size, not reach (§5). It also writes into the core three concepts that only exist to make peers work: an App World, `scope`, and definition caches.

### 4.2 Candidate 2: a main World plus entity-owned sub-Worlds inside one App

The lead's sketch, written out as a feature of `luna-app`'s module host.

**Rules:**

1. `app.world` stays the **main World**. It holds every service (platform, renderer, UI host, assets, script host, agent link) and the main game.
2. A **sub-World** is a `World` plus a `Schedule` plus module instances, kept by the App in a table keyed by an entity of the main World that holds `luna-app::SubWorld { modules, run }`.
3. Only **simulation modules** may be installed in a sub-World. The manifest gains `sim = true` (gameplay, `luna.scene`, `luna.logic`, `luna.physics`, script modules). Services stay in the main World only.
4. A module loaded once in the App is installed into each sub-World with its own instance. That is the same definition/install split as candidate 1, limited to `sim` modules.
5. Capabilities, eval, MCP and C take an optional sub-World entity. Without it they act on the main World.
6. The main World's renderer draws a sub-World into a texture.

**Rust API:**

```rust
impl App {
    pub fn create_sub_world(&mut self, modules: &[&str], run: Run) -> Result<Entity, ModuleError>;
    pub fn sub_world(&mut self, e: Entity) -> Option<&mut World>;
    pub fn invoke_in(&mut self, target: Option<Entity>, id: &str, args: Value) -> Result<Value, CapError>;
}
// Capability handlers: Fn(&mut App, Target, Value), since a handler can no longer assume app.world.
```

**Example:**

```rust
let replay = app.create_sub_world(&["luna.scene", "luna.physics", "game.combat"], Run::Manual)?;
app.sub_world(replay).unwrap().restore(&app.world.snapshot(false))?;
app.invoke_in(Some(replay), "ecs.snapshot.save", json!({}))?;
```

**Where it breaks:**

- **Modules learn the define/install split anyway.** A module loaded once and installed into several sub-Worlds needs per-install instances. For a native hot module, one loaded library serving several sub-Worlds needs the ABI's instance state (candidate 1's W4), because its statics would be shared. For a script module, one evaluated context serving several sub-Worlds needs `m.install` and the ban on module globals (candidate 1's §10).
- **Capability handlers lose `app.world`.** 64 `.capability(` registration sites in 10 crates must take a target (§5).
- **Services in the main World only** means the script host is a service and script modules are `sim` modules. So the host must install a script into a World other than its own: a cross-World install, the hardest part of candidate 1.
- **Assets:** sub-World entities cannot point at the main World's asset entities (ADR 0012, one handle per World). Asset entities must be copied in, as in candidate 4.

In short, candidate 2 saves candidate 1's App World and `scope` but keeps most of its module-host work.

### 4.3 Candidate 3: realms in one World

**Rules:**

1. One App, one World. A **realm** is a partition of the World's entities: each entity of realm *r* > 0 carries the core tag `luna-ecs::Realm<r>` (registered per realm). Like the core tags `Prefab` and `Disabled`, a realm tag hides its tables from every query that does not name it.
2. Everything a World holds once is held **per realm**: `Time`, `FixedTime`, `Rng`, `StepInput`, physics settings, module singletons. Singletons become `(name, realm)`.
3. The schedule runs each realm's systems with the realm's tag added to every query, and runs `Fixed` per realm with that realm's `FixedTime`.
4. Module caches are per realm: a physics side world per realm and render visibility per realm.
5. A realm is created from another realm by `snapshot_tree` plus `load_remapped`, which gives new ids.
6. Snapshots hold every realm. A camera has a realm mask.

**Rust API:**

```rust
impl World {
    pub fn create_realm(&mut self) -> Realm;
    pub fn singleton_in(&mut self, realm: Realm, name: &str) -> Entity;
    pub fn copy_realm(&mut self, from: Realm) -> Result<(Realm, Vec<(Entity, Entity)>), EcsError>;
}
// QueryState gains a realm; SystemDesc gains `realms`.
```

**Example:**

```rust
let replay = app.world.create_realm();
let (replay, map) = app.world.copy_realm(Realm::MAIN)?; // new entity ids, remapped fields
app.world.get_mut::<Camera>(pip_camera).unwrap().realms = replay.mask();
```

**Where it breaks:**

- **Replay determinism, by construction.** Live and replay realms share one allocator, so every spawn in the live realm changes the ids the replay realm gets next. The replay's ids also start different from the live ones (`load_remapped`). Simulation that orders or seeds by entity id then diverges: paradigm §12.4 seeds a per-entity `Rng` from "(world seed, entity bits)", and physics sorts by entity. The prototype measured how little it takes: **one** extra spawn in the source after the fork made the copy's next entity differ (§7, tests 3 and 4).
- **Every module changes.** 146 singleton lookups in 14 crates take a realm, 98 queries and 35 systems gain a realm filter, 117 `Time`/`FixedTime` mentions become per realm, and 18 per-World caches become per realm.
- **Replay restore is remapped**, so a recording that names entities must be translated.

Unreal ships this model and keeps its opt-in experimental (§3).

### 4.4 Candidate 4: child Worlds (the recommended model)

**Rules:**

1. **The App does not change.** It holds one World, its schedule, its modules and its capabilities. A game with one World is written exactly as today.
2. **A child World is an `App`**, owned by an entity of its host World that holds `luna-app::ChildWorld { kind, run, rate }`. The entity is the child's handle on every surface (ADR 0012: one handle). Despawning it drops the child.
3. **A kind names a child's modules**: `App::define_world_kind("replay", |app| …)`, or `[world <kind>]` in `project.luna`. A child gets the modules of its kind and nothing else. Kinds list simulation and content modules. Modules that own an OS or GPU resource (platform window, renderer device, agent socket, docs server) stay in the host.
4. **A module is written once and loaded into each App that lists it.** Its instance, cache, `ModuleCache` slots, native statics (a shadow copy per load) and script globals belong to that App. Nothing is shared between Worlds unless the host passes it on.
5. **Children step inside the host's frame.** In the host's `PostUpdate`, the core system `luna.core.worlds` runs `update` for each child with `run = frame`, in entity order. Before that it writes the child's `Time.delta` from the host's (`rate` times the host delta; with `rate` 0 the child runs one fixed step per update, as a headless App does). A child with `run = manual` steps only through `world.step`.
6. **A child can start as a copy of its host.** `world.create { from: "host" }` spawns the owning entity, snapshots the host and restores the bytes into the new child. The child then has the host's entity ids, allocator, fixed step and seed.
7. **Agents, eval and C reach a child through its entity.** `world.invoke { world, id, args }` runs any capability in the child, `script.eval` included. `luna_world_app(app, world, &child)` hands C the child as a `LunaApp*`.
8. **A host snapshot holds its children.** Before `ecs.snapshot.save`, the core writes each child's snapshot as the blob `luna-app::world` on its entity. Loading such a snapshot makes each child again from its kind and its blob.
9. **Drawing a child is data in the host.** `luna-renderer::WorldView { world, target }` makes the host's renderer draw the child's main camera into the host's `GpuTexture` `target`. A camera material or a `UiSubViewportHost` then shows it.
10. **Nothing crosses between Worlds implicitly.** No component of one World names an entity of another, except the host's `ChildWorld` and `WorldView` entities, which name their own child by the owning entity. Data moves only through capabilities, snapshots and explicit copies.

**Rust API** (in `luna-app`, the core, because the renderer and C reach children from the host World and modules may not call each other's Rust, D7):

```rust
component! {
    /// Owns a child World: an App of kind `kind`, stepped each host frame (`run` 1) or by hand (0),
    /// with `rate` times the host's frame time (0: one fixed step per update).
    pub struct ChildWorld { #[symbol] pub kind: u32, pub run: u32, pub rate: f32 }
}

impl App {
    /// Registers a kind of child World: `make` adds its modules to each new child of the kind.
    pub fn define_world_kind(&mut self, kind: &str,
        make: impl Fn(&mut App) -> Result<(), ModuleError> + Send + Sync + 'static);
    /// Spawns a `ChildWorld` entity and makes its App: empty, or a copy of this World now.
    pub fn create_world(&mut self, kind: &str, run: Run, copy: bool) -> Result<Entity, CapError>;
}

/// The child App owned by `world` in `host`, for code that holds only the host World
/// (the renderer, C, tests).
pub fn with_world<R>(host: &World, world: Entity, f: impl FnOnce(&mut App) -> R) -> Option<R>;
```

**Example:**

```rust
let mut app = App::new();
app.add_module(SceneModule)?;
app.add_module(PhysicsModule::default())?;
app.add_module(CombatModule::default())?;            // the live game, as today
app.define_world_kind("replay", |app| {
    app.add_module(SceneModule)?;
    app.add_module(PhysicsModule::default())?;
    app.add_module(CombatModule::default())          // the same module, its own instance
});
let replay = app.create_world("replay", Run::Manual, true)?;   // a copy of the live World
with_world(&app.world, replay, |r| r.run_fixed(60));            // one second ahead
app.world.despawn(replay);                                      // gone
```

**Where it breaks:** §9 lists its limits. None of them is in the fit list.

### 4.5 Considered and dropped without a full write-up

- **One World, snapshots swapped in and out each frame.** This would save the live state, restore the replay state, step, draw and restore the live state again. Restore costs about 155 ns per entity (#207 bench: 15.6 ms for 100,000 entities), so this costs two restores per frame, and every cache rebuilds after each restore (change-log readers get `None`). Too slow, and it is still a second World in time.
- **Separate processes.** The web build is one wasm instance, and a GPU texture cannot cross processes there.
- **A render world filled by extraction** (Bevy's model). luna rejected it (paradigm §1). It also solves only drawing, not simulation.
- **Quantum's predicted and verified frames.** These are two copies of one game state for rollback ([Frames](https://doc.photonengine.com/quantum/current/manual/frames)), not two simulations. luna's equivalent is the rollback ring of paradigm §13.4, which is orthogonal to multi-World.

---

## 5. Measured complexity

`research/multi-world-models/scripts/measure.sh` at `a8884c5f`. "Sites" are grep counts in `crates/*/src` unless stated otherwise.

| Repo fact | Count |
|---|---|
| `app.world` in `src` (inline unit tests included) / in `tests/` / crates | 193 / 1,926 / 14 |
| Modules (`impl Module for`) | 22 |
| Capability registration sites (`.capability(`) | 64 in 10 crates |
| Per-World cache statics (`ModuleCache`/`Slot`) | 18 |
| Singleton lookups (`find_singleton`/`.singleton(`) | 146 in 14 crates |
| `Time`/`FixedTime` mentions | 117 |
| Queries built (`.query::<`, `QueryState<`) / systems registered | 98 / 35 |
| C functions / taking `LunaApp*` / hot host functions (ABI 2.5) | 143 / 131 / 32 |
| Statics holding ids or cursors in the hot examples | 20 |
| MCP tools | 4 |
| Fields of the renderer cache `Gpu` / derived from one World (hand count) | 51 / ~35 |

What each model must touch:

| | 1. Peer Worlds | 2. Sub-Worlds in one App | 3. Realms | **4. Child Worlds** |
|---|---|---|---|---|
| Rust API | `app.world` removed; `define`, `install`, `create_world`, `clone_world`, `Index<WorldId>`; capability handlers take a target | `create_sub_world`, `invoke_in`; capability handlers take a target; per-install instances | realm on singletons, queries, systems, time | **none removed**; `define_world_kind`, `create_world`, `with_world`, `ChildWorld` added |
| Call sites to migrate | 2,119 `app.world` (193 + 1,926) plus 64 capability sites | 64 capability sites, plus the install path of every module | 146 singleton + 98 query + 35 system sites, 117 time mentions | **0** |
| C ABI | 131 signatures change → ABI 3, plus 7 functions | a target on capability callbacks, plus sub-World access | realm parameter on spawn, singleton and query functions | **+1 function** (`luna_world_app`), ABI 2.6, append-only |
| Hot ABI | +2 host functions, SDK `&self`, 20 example statics moved | the same as 1 | realm on host functions | **none** natively (shadow copy per App); see §9 for linked modules |
| MCP / agent link | `world` argument on `luna_invoke` and the link | `world` argument | `realm` argument | **none**: `world.invoke` is a capability |
| `script.eval` | `luna.world` per target, `luna.worlds()`, `invoke(.., {world})` | per target | realm filter in eval queries | **none**: eval runs in the child through `world.invoke` |
| `project.luna` | `[world]` sections required, `main_scene` moves | sub-World module lists | — | optional `[world <kind>]` sections |
| Modules that change | all 22 (`scope`, capability targets); renderer, platform, assets split into App and World parts | every capability module; script host; renderer; assets | every module with singletons, time, queries or caches | **renderer** (per-World scene cache, `WorldView`); **assets** (copy assets into a child, §8.6); core (`luna.core.worlds`) |
| New concepts for a module author | 8: definition/install, `scope`, App World, definition cache, World target, default World, `m.install` and no module globals, grant `worlds` | 5: `sim` flag, install per sub-World, World target, `m.install` and no module globals, sub-World entity | 4, on every line: realm of an entity, realm singletons, realm filters, realm caches | **0** (a game author learns 3: a kind, the `ChildWorld` entity, `world.invoke`) |
| Engine changes in `luna-ecs` | shared blob bytes, `Seed`, `run_stage` | — | realms in tables, queries and the schedule | **none** |
| Slices | 10 (W1–W10) | ~7 | ~8 | **3** (§8.11) |
| Prototype lines | — | — | — | ~230 for the child-World part of `research/multi-world-models/src/lib.rs` |

---

## 6. Fit

| Fit item | 1. Peer | 2. Sub-Worlds | 3. Realms | **4. Child Worlds** |
|---|---|---|---|---|
| Kill-cam beside the live World | `clone_world` | restore into a sub-World | copy a realm: new ids, shared allocator | **`world.create {from: host}`**; same ids (prototype test 2) |
| Full re-simulation from a recording | manual World + recorded `StepInput` | same | breaks: live spawns shift replay ids | **manual child + a replay module writing `StepInput`** |
| Rewind and step | restore + `run_fixed` | same | remapped restore of a realm | **`world.invoke {id: "ecs.snapshot.restore"}` + `world.step`** |
| Determinism and snapshots | per World; no App-level save of several Worlds designed | sub-World state outside the main snapshot unless saved as a blob | one snapshot holds all realms; replay not deterministic | **host snapshot holds each child as a blob** (prototype test 5) |
| Saving a game holding a replay World | not designed | as a blob | yes | **yes, tested** |
| One World inside another's viewport | `ExternalTexture` + per-World renderer scenes | `WorldView` + renderer split | realm mask per camera, culling per view | **`WorldView` + renderer split** |
| Assets | asset entities per World, bytes shared in `luna-ecs` | copies (cross-World references refused) | shared for free | **copies** (from the clone, or copied from the host); sharing bytes later, as in 1 |
| Agents | `world` on every call, default World | `world` on every call | `realm` on every call | **`world.list`, `world.invoke`**; the host is the default |
| `script.eval` | per target | per target | realm-aware | **runs in the child via `world.invoke`** (prototype test 6) |
| Script map #204 | `m.install`, ban on module globals, one context per module per App | the same | queries must filter realms | **no change**: module-level variables stay a per-App cache; one context per module per child |
| Where it breaks | size | module-host work equal to most of 1 | replay determinism | the limits in §9 |

---

## 7. The prototype

`research/multi-world-models/` is a standalone crate on today's `luna-app`, `luna-ecs` and, in tests, `luna-script`. **No engine crate was changed.** `src/lib.rs` has a module `proto.worlds` that implements rules 1–8 of candidate 4 except `rate`: `ChildWorld`, kinds, `create`, `clone_host`, stepping in the host's `PostUpdate`, `world.create`, `world.invoke`, `world.step`, and saving children as blobs (an explicit `save_children` call, where the engine would hook `ecs.snapshot.save`). It has about 230 lines with docs. It also has two toy modules. `proto.game` spawns a bullet per fixed step with a spread drawn from its entity id, as luna's per-entity `Rng` is seeded from the entity bits (paradigm §12.4), and keeps the newest 8. `proto.toast` is a presentation module that shows a toast at step 3 and removes it at step 12, as UI spawns and despawns widgets.

Run with `slot.sh research/multi-world-models/scripts/check.sh` (format check, tests, release benchmark pinned to cores 0–11).

**Tests** (`tests/child_worlds.rs`, all passing):

1. *Children step in each host frame or by hand and answer capabilities.* Two children run beside the host, one per frame and one manual (`world.step`). `world.invoke` reaches the child's own `module.list`, which lists `proto.game` but not the host's `proto.worlds`. Despawning the entity drops the child.
2. *A clone with the same modules continues exactly as its source.* The clone is made at step 6 and run 30 frames. Bullets are equal every frame, and the entity ids are equal too. The first version of the prototype spawned the owning entity *after* the snapshot, and the host's ids then ran one ahead of the clone's. Spawning it before the snapshot fixed that, which is rule 6.
3. *Presentation spawns in the source make a simulation-only clone diverge.* The source runs `proto.game` and `proto.toast`. A clone of kind `sim+toast` matches for 30 frames. A clone of kind `sim` diverges at **step 13**, the step after the source despawned its toast: the source's next bullet took the toast's slot, the clone's took another, and the drawn spread differs.
4. *Spawning in the source after the fork shifts the ids of later spawns.* One spawn in the host (a second child's entity) is enough for the next bullet to differ.
5. *A host snapshot holds its children and brings them back.* A manual child is stepped to step 12, saved as a blob and the host snapshotted. A fresh host restoring that snapshot makes the child again from its kind and blob, with the same bullets and step.
6. *A script module runs unchanged in each World.* `example.counter_js` (the demo's script module, unchanged) is loaded into the host and into a child of kind `scripted`. 3 counters are spawned in the child through `world.invoke` and 1 in the host, then 4 frames run. `script.eval` returns `[4, 4, 4]` in the child (through `world.invoke`) and `[4]` in the host. Two Apps evaluating the same script module in one process conflict nowhere.

**Benchmark** (`src/bin/bench.rs`, release, medians of 7, cores 0–11):

| Children stepped per host frame (each with `proto.game`) | Host frame µs | Per child µs |
|---|---|---|
| 0 | 0.46 | — |
| 1 | 0.93 | 0.47 |
| 4 | 2.10 | 0.41 |
| 16 | 6.68 | 0.39 |
| 64 | 26.32 | 0.40 |

| Host entities | Snapshot MB | Clone into a new child (snapshot + `App::new` + modules + restore) ms |
|---|---|---|
| 10,000 | 0.4 | 0.96 |
| 100,000 | 3.6 | 10.34 |

A child's per-frame overhead is flat to 64 children. A child with `luna.scene`, `luna.logic` and `luna.physics` was measured for #207 at 2.0 µs per idle frame and 354 µs to create, since each "World" of that bench was already an App. Cloning is dominated by restore, about 100 ns per entity here. That is fine for starting a replay or a preview, and too slow for per-step rollback, which stays the rollback ring of paradigm §13.4.

Not measured: a child with `luna.script` (one JS context per script module per child), the renderer split, and anything in the browser.

---

## 8. The recommended model in detail

### 8.1 The rules

The ten rules of §4.4. In one sentence: **a child World is a whole App owned by an entity of its host; it gets its modules from a named kind, steps inside the host's frame, and is reached through its entity.**

### 8.2 The frame

```
host App::update:
  First … Fixed … Update            host input, agent link receive, the live game's steps
  PostUpdate: luna.core.worlds      for each child with run = frame, in entity order:
                                      write Time.delta = rate × host delta; child.update()
                                      (its whole schedule and its own invoke boundary)
  PostUpdate (rest), Render, Last   host propagation and UI; the renderer draws the host
                                      and every WorldView; agent link reply
  host invoke boundary              world.invoke / world.step / world.create run here
```

Children run between the host's input and its rendering. This is the order Bevy's issue #18884 asks for and Bevy's fixed main-then-sub-apps order cannot give. A child's results never depend on the host's order, because nothing flows between them implicitly (rule 10).

### 8.3 Rust

The core API is in §4.4. Removing a child is despawning its entity. Changing how it runs is writing its `ChildWorld` (`run`, `rate`). Agents do both with `script.eval` (`luna.world.despawn`, `luna.world.set`), as for any entity. A module is written as today, and the same struct goes into the host and into any kind:

```rust
impl Module for CombatModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.combat", "0.3.1").requires("luna.physics", "^1.0")
    }
    /// Runs once per App the module is added to: the host's or a child's.
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let hits = ctx.world().register_channel::<HitEvent>(256);
        self.hits = Some(ctx.world().channel_cursor(hits)); // this App's cursor
        Ok(())
    }
}
```

### 8.4 C

```c
#define STR(s) s, sizeof(s) - 1

struct LunaApp *app, *replay;
LunaBuf out;
luna_app_create(&app);
/* ... add modules, run the live game ... */
luna_capability_invoke(app, STR("world.create"),
                       STR("{\"kind\":\"replay\",\"run\":0,\"from\":\"host\"}"), &out);
uint64_t world = /* out's "world" */;
luna_buf_free(&out);
luna_world_app(app, world, &replay);       /* borrowed until the entity is despawned */
luna_entity_get(replay, entity, component, &value); /* any of the 131 functions */
```

`luna_world_app` is the only new function: `LunaStatus luna_world_app(LunaApp *app, uint64_t world, LunaApp **out)`, which returns `NOT_FOUND` for an entity that owns no child. C modules need no change, because each App calls their load function, and their per-App state is already keyed by World id.

### 8.5 Script modules

Nothing changes. The demo's counter module ran unchanged in a child (§7 test 6). Module-level variables remain "a cache rebuilt by `load`" (paradigm §14), and since each App evaluates the module in its own contexts, that cache is per World with no rule to enforce. For #204 this means **no `m.install`**: the registry design returns to "the registry is the module" (#205's recommendation) without a per-World layer.

### 8.6 Assets

- **A child copied from the host** has the host's asset entities in its snapshot, so its `MeshInstance.mesh` fields point at its own copies with the same ids.
- **An empty child that loads content** gets assets from the host. `luna.assets` in the host copies the asset entities a scene references into the child (`snapshot_tree` of each asset plus `load_remapped` in the child, keeping `AssetId`), then the child loads the scene, whose references resolve by `AssetId` against those copies (A2's `asset_refs`). This is one function over existing primitives. Children do not run `luna.assets` themselves: two databases over one root would scan, watch and write one import cache twice.
- **Memory:** a child holds its own copy of asset bytes and, until the renderer keys uploads by `Asset.key`, its own GPU uploads. Sharing bytes (`Arc<[u8]>` blobs, #207 Question 5) is independent of this model and can come when a measurement asks.

### 8.7 Rendering

`luna-renderer::WorldView { world: Option<Entity>, target: Option<Entity> }` on a host entity draws the child's main camera into the host's `GpuTexture` `target` each frame. That texture is a camera target like any other, so a `UiSubViewportHost` shows it as picture-in-picture, and a material can use it. The renderer's cache splits its ~35 World-derived fields into a scene cache per World id (the host's, plus one per viewed child). Its device, pipelines and surfaces stay shared. This split is the same work candidates 1 and 2 need. Godot's `Viewport.own_world_3d` (a viewport showing another world) is the user-facing analog.

### 8.8 Agents, MCP and eval

```jsonc
// The Worlds: the host's children, with their kind, run mode and step.
{"name": "luna_invoke", "arguments": {"id": "world.list", "args": {}}}
// → {"worlds": [{"world": 4294967303, "kind": "replay", "run": 0, "step": 9120, "entities": 1532}]}

// A copy of the live World, stepped one second ahead.
{"name": "luna_invoke", "arguments": {"id": "world.create", "args": {"kind": "replay", "run": 0, "from": "host"}}}
{"name": "luna_invoke", "arguments": {"id": "world.step", "args": {"world": 4294967303, "frames": 60}}}

// Any capability in the child, eval included.
{"name": "luna_invoke", "arguments": {"id": "world.invoke", "args": {"world": 4294967303,
  "id": "script.eval", "args": {"code": "return luna.world.query(Health).length"}}}}

// Removing it: despawn the entity.
{"name": "luna_invoke", "arguments": {"id": "script.eval", "args": {"code": "luna.world.despawn(4294967303)"}}}
```

The four MCP tools and the agent link do not change. A child's capability that the host lacks is described through `world.invoke` of `docs.get`.

### 8.9 Determinism and what replay will need

A child's results depend only on its World, its `StepInput` and its seed, because it shares nothing with its host (rules 4 and 10). What replay will need, and where this model provides it:

| Replay needs | Provided by |
|---|---|
| a World beside the live one with the same ids | `world.create {from: host}` (§7 tests 2, 5) |
| its own pace: pause, step, fast-forward | `run = manual`, `world.step`, `rate` |
| rewind | `world.invoke {id: "ecs.snapshot.restore"}` of a keyframe (restore exists today), then `world.step` |
| input from a recording only | a `replay` kind holds no platform module; a later replay module writes `StepInput` per step from a recording |
| no side effects (network, saves, achievements) | structural: a kind lists only what it needs |
| drawn in a viewport | `WorldView` (§8.7) |
| saved inside a save game | the child blob on its entity (§7 test 5) |
| divergence checks | `ecs.snapshot.save` hashes per step through `world.invoke`, as `crates/luna-demo/tests/determinism.rs` does for one World |
| **the same entity ids as the recorded World, step after step** | **open (Question 6)**. A replay matches its source only when both spawn the same entities in the same order (§7 tests 3, 4). A live World whose UI spawns widgets in the same allocator as its simulation cannot be re-simulated by a simulation-only World. This holds for every model, and it is worst for realms. |

Not built: recording, keyframes, the replay module, rewind UI.

### 8.10 `project.luna`

```luna
[project]
name = "Luna demo"
version = "0.1.0"
modules = [luna.platform, luna.assets, luna.renderer, luna.script, luna.agent_link,
           luna.scene, luna.physics, luna.ui, demo, example.counter_js]
main_scene = @scene.luna#4nqfxpn5nv

// A kind of child World: what each child of this kind loads. No section, no kinds.
[world replay]
modules = [luna.scene, luna.logic, luna.physics, demo, example.counter_js]

[world preview]
modules = [luna.scene, luna.physics]
```

A game without `[world]` sections is exactly today's game.

### 8.11 Slices

| Slice | What | Depends on |
|---|---|---|
| M1 | Child Worlds in the core: `ChildWorld`, kinds (Rust and `[world <kind>]`), `create_world` empty or copied, `luna.core.worlds` stepping with `rate`, removal by despawn, `world.list` / `world.create` / `world.invoke` / `world.step`, children saved as blobs by `ecs.snapshot.save` and remade on restore, `with_world`; a clone-determinism test | — |
| M2 | Drawing a child: the renderer's per-World scene caches, `WorldView`, the demo showing a child in a `UiSubViewportHost`, a screenshot test | M1 |
| M3 | Reach: `luna_world_app` (ABI 2.6), copying assets from the host into a child, guide and eval examples, the paradigm's as-built note | M1 |

---

## 9. Why the others lose, and the limits of the winner

**Candidate 1 (peer Worlds)** meets every goal at the highest cost. It changes 2,119 call sites, 131 C signatures and the hot ABI, rewires every module's install path and adds three concepts that exist only for peers (App World, `scope`, definition caches). Most of that cost buys symmetry between Worlds, which the goals do not ask for. The goals ask for a main game plus extra simulations next to it.

**Candidate 2 (sub-Worlds in one App)** looks lighter, but one definition installed into several Worlds is exactly what forces per-install instances, `m.install`, the hot ABI's instance state and capability targets. It keeps most of candidate 1's module-host work. Candidate 4 gets the same shape (a main World and entity-owned extra Worlds) by making the sub-World a whole App, so the per-install problem disappears: each App loads its own instance.

**Candidate 3 (realms)** is the cheapest for assets and rendering, and it fails the goal that matters most for the future. Replay needs a second simulation whose entity allocation and clock are its own. Realms share both, and the prototype shows one stray spawn is enough to diverge.

**Candidate 4's limits,** none of them in the fit list:

1. **No implicit data between Worlds.** A host HUD that shows a child's numbers needs an explicit copy (a capability, or a host system using `with_world`). This is deliberate, and it is the same rule as #207's §2.3.
2. **Assets are copied per child** until shared blob bytes and content-keyed GPU uploads come (§8.6).
3. **A JS context per script module per child.** Memory grows with children times script modules. It is not measured yet, and it matters only for games with many scripted children.
4. **Linked hot modules (the web build) share statics between Apps.** The hot examples keep component ids and cursors in 20 statics, so a linked module added to two Apps would mix them. Native builds are unaffected (a shadow copy per load). Until the SDK gives instance state (#207's W4, only if needed), a linked module is added to one App per process.
5. **A child's capabilities are not in the host's catalog** unless the host loads the same module. Agents reach them with `world.invoke` and its `docs.*`.
6. **Children of children** fall out of the model: a child App has the core too, so it can own children of its own. Nothing special is designed for them.

---

## 10. Questions for the human

1. **The model.** Extra Worlds are child Apps owned by entities of the host World, and the main game stays `app.world` with no change to modules, C or the hot ABI.
   - *Recommendation:* adopt it. It meets every goal in #206 with 3 slices and keeps every module as written. The prototype runs it on today's engine.
2. **Where child Worlds live.** In the core (`luna-app`, `luna.core` capabilities) or in a module `luna.worlds`.
   - *Recommendation:* the core. The renderer (`WorldView`) and C (`luna_world_app`) must reach a child from the host World, and modules may not call each other's Rust (paradigm D7).
3. **How a child is named.** By its owning entity only, or also by a unique name.
   - *Recommendation:* the entity only. It is luna's one handle (ADR 0012), it is saved and restored with the host, and agents get it from `world.list`. A game that wants names puts `luna-scene::Name` on the entity.
4. **Assets in a child.** Copies of the host's asset entities (from a clone, or copied by `luna.assets`), with no asset database in children.
   - *Recommendation:* copies now. Share bytes and GPU uploads when a measured game needs it.
5. **Agents.** `world.invoke` as a capability, or a `world` argument on MCP `luna_invoke` and the agent link.
   - *Recommendation:* the capability. It needs no change to MCP or the agent link. Add the argument only if agents in practice keep wrapping calls.
6. **Replay and presentation spawns (a finding, not needed now).** A re-simulation matches its source only when both spawn the same entities in order. UI and other presentation modules spawn in the same allocator as the simulation. There are three options for when replay is built: (a) entities spawned outside `Fixed` take ids from a separate range, so the simulation's allocation sequence is its own; (b) the replay World runs every spawning module and is fed the recorded platform frames, not only `StepInput`; (c) a game that needs exact replays runs its simulation in a child and only presents in the host, which is Quantum's split.
   - *Recommendation:* decide when replay is designed, and record the constraint in the paradigm now. (a) looks cheapest and keeps one-World games as they are.
7. **Script modules and #204.** With child Apps, no `m.install` is needed. Module-level variables stay a per-App cache, as paradigm §14 says today.
   - *Recommendation:* drop `m.install` from the #204 design and keep "the registry is the module" as #205 recommended.
8. **Linked hot modules in several Apps on the web.**
   - *Recommendation:* document "one App per linked module" for now. Give the SDK instance state only when a game needs a linked module in a child.
