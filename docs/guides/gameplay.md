# Gameplay guide

Written for the paradigm. APIs introduced by a refactor ticket that has not landed are marked with its id (R11-xx).

How a gameplay programmer writes a feature in luna. Gameplay is modules, like every other part of the engine ([module-authoring.md](module-authoring.md)); this guide shows the gameplay side of the contract with one feature written four ways: a Rust module, a hot module (wasm), C, and an agent through MCP. The rules behind it are in [design/paradigm.md](../design/paradigm.md) §8, §9, §12 and §13.

## 1. The feature

**A damage zone.** A zone is a sensor volume. Every entity tagged `combat.damageable` with a `Health` component that stands inside it loses `damage` health every `period` seconds. Each hit sends a `HitEvent` intent; a presentation system flashes the victim's material. Agents create zones with `combat.zone.create`.

Data contract of module `game.combat`:

| Item | Kind | Fields |
|---|---|---|
| `game-combat::Health` | component (input) | `current: f32`, `max: f32` |
| `game-combat::DamageZone` | component (input) | `damage: f32`, `period: f32` |
| `game-combat::Inside` | component (output, on the zone) | `count: u32`, `entities: [entity; 8]` (more spill to blob `game-combat::inside`) |
| `game-combat::HitEvent` | channel record (intent) | `target: entity`, `source: entity`, `amount: f32` |

It reuses: `luna-scene::Transform`, the physics sensor (`RigidBody { sensor: true, events: TRIGGER }`) and its `TriggerEvent` channel (R11-11), a `luna-logic::Timer` on the zone and `luna-logic::Tags`.

## 2. Where the code goes

| Stage | What runs | This feature |
|---|---|---|
| `Fixed`, before `fixed.gameplay` | timers, state machines, `StepInput` (engine modules) | the zone's `Timer` ticks |
| `Fixed`, at `fixed.gameplay` (no `before` / `after`) | gameplay simulation | `game.combat.apply_damage`: on `TimerFired` for a zone, damage everything in `Inside`, send `HitEvent` |
| `Fixed`, after `fixed.gameplay` | physics, then transform propagation | physics sends `TriggerEvent`; `game.combat.track` (after label `luna.physics.events`) updates `Inside` |
| `Update` | presentation, per frame | `game.combat.flash`: consumes `HitEvent`, writes a flash parameter on the victim's material |
| `PostUpdate`, `Render` | propagation, UI, rendering | nothing |

`Fixed` is one stage that runs once per fixed step; order inside it comes from labels around the anchor `fixed.gameplay`. A gameplay system without constraints runs at the anchor: after this step's timers and input, before physics (as Unity runs script `FixedUpdate` before its physics step). Gameplay that needs this step's physics results declares `after("luna.physics.events")`. Simulated state (`Health`, `Inside`, timers) changes only in `Fixed`; presentation (`flash`) only in `Update`. Order between modules uses labels (`after("luna.physics.events")`), never another module's system name.

## 3. As a Rust module

```rust
pub mod contract {
    use luna::component;
    component! { pub struct Health { pub current: f32, pub max: f32 } }
    component! { pub struct DamageZone { pub damage: f32, pub period: f32 } }
    component! { pub struct Inside { pub count: u32, pub entities: [Entity; 8] } }
    component! { pub struct HitEvent { pub target: Entity, pub source: Entity, pub amount: f32 } }
}

impl Module for CombatModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.combat", "0.1.0")
            .requires("luna.physics", "^1").requires("luna.logic", "^1")
            .contract_components(&["Health", "DamageZone", "Inside"]).contract_channels(&["HitEvent"])
            .grant_world_write("luna.physics")                     // spawning the zone's sensor body
            .determinism(Determinism::Threads)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.register::<Health>()?; ctx.register::<DamageZone>()?; ctx.register_output::<Inside>()?;
        let hits = ctx.register_channel::<HitEvent>(ChannelBounds { capacity: 4096, payload_bytes: 0 })?;
        let damageable = ctx.intern("combat.damageable");

        // Membership follows trigger edges, never a scan of all entities.
        ctx.system(SystemDesc::new("game.combat.track", Stage::Fixed).after("luna.physics.events"),
            move |triggers: Events<TriggerEvent>, mut inside: Lookup<Mut<Inside>>, tags: Lookup<&Tags>| {
                for ev in triggers.read() {
                    if !tags.get(ev.other).is_some_and(|t| t.has(damageable)) { continue; }
                    if let Some(mut set) = inside.get_mut(ev.sensor) {
                        if ev.kind == TriggerKind::Entered { set.insert(ev.other) } else { set.remove(ev.other) }
                    }
                }
            })?;

        // Damage on the zone's timer; hits are intents, applied effects are data.
        ctx.system(SystemDesc::new("game.combat.apply_damage", Stage::Fixed).label("game.combat.damage"),
            move |fired: Events<TimerFired>, zones: Lookup<(&DamageZone, &Inside)>,
                  mut health: Lookup<Mut<Health>>, mut cmd: Commands| {
                for ev in fired.read() {
                    let Some((zone, inside)) = zones.get(ev.entity) else { continue };
                    for &target in inside.iter() {
                        if let Some(mut h) = health.get_mut(target) {
                            h.current = (h.current - zone.damage).max(0.0);
                            cmd.send_event(hits, &HitEvent { target, source: ev.entity, amount: zone.damage });
                        }
                    }
                }
            })?;

        // Presentation: once per real step, never during a rollback re-run.
        ctx.system(SystemDesc::new("game.combat.flash", Stage::Update),
            |hits: Events<HitEvent>, mut cmd: Commands| {
                for ev in hits.read().filter(|e| !e.resimulating) { cmd.insert(ev.target, Flash { remaining: 0.15 }); }
            })?;

        ctx.capability(CapabilityDesc::new("combat.zone.create", Effects::Mutating)
            .summary("Creates a damage zone: a box sensor that hurts damageable entities inside it.")
            .input_schema(zone_schema())
            .example(json!({"position": [0, 0, 0], "half_extents": [2, 1, 2], "damage": 5, "period": 0.5}), "a small trap"),
            |ctx: &mut CapCtx, args| Ok(json!({"entity": spawn_zone(ctx, args)?})))?;
        Ok(())
    }
}
```

`spawn_zone` spawns the `damage_zone` prefab (§7) and writes its settings; it never calls physics functions. Each channel record carries the `resimulating` flag of `FixedTime` at the time it was sent (R11-10), so the flash system skips hits that a rollback re-run sends again.

## 4. As a hot module (wasm)

Same data contract, same systems, built against `luna-abi` only. `combat.toml` next to `combat.wasm`:

```toml
name = "game.combat"
version = "0.1.0"
abi = "2.0"
determinism = "threads"
[[requires]]
name = "luna.physics"
version = "^1"
[[requires]]
name = "luna.logic"
version = "^1"
[contract]
components = ["Health", "DamageZone", "Inside"]
channels = ["HitEvent"]
[grants]
world_write = ["luna.physics"]
```

```rust
fn load(host: &Host) -> Status {
    host.register_component(component_json!("Health", { current: f32, max: f32 }))?;
    // ... DamageZone, Inside (output), channel HitEvent ...
    host.register_system(SystemDesc::new("game.combat.apply_damage", "fixed")
        .label("game.combat.damage")
        .reads_events("luna-logic::TimerFired")
        .read("DamageZone").read("Inside")
        .write_marked("Health")
        .sends("HitEvent"), SYS_DAMAGE)
}
```

- The host runs exclusive or query-shaped systems the same way it runs Rust ones; inside the call the module reads declared channels and other entities with `events_read` and `get` (R11-15).
- A wasm module keeps no state between calls except caches. Cursors into channels are stored by the host per system, or in a component if the module wants them saved.
- It runs within its fuel and memory limits; an endless loop faults the module, not the frame (R11-26).

## 5. From C

```c
luna_module_begin(app, combat_manifest_json, len);
luna_component_register(app, health_json, n, &health);
luna_events_register(app, hit_channel_json, n, &hits);
luna_system_add(app, apply_damage_desc_json, n, apply_damage, NULL);   /* SystemDesc JSON, fixed */
luna_capability_register(app, zone_create_desc_json, n, zone_create, NULL);
luna_module_end(app);

static int32_t apply_damage(void *user, const LunaChunk *chunk, LunaCommands *cmd) {
    /* read TimerFired with luna_events_read on the declared channel, look up zones and victims
       with luna_chunk_get, write Health through the chunk columns, luna_commands_send_event(hits, ...) */
    return LUNA_OK;
}
```

A script host does the same on behalf of a script: the script becomes the child module `game.combat` with the same manifest, and its functions are bound to these callbacks (paradigm §14).

## 6. By an agent

An agent sees four MCP tools and calls capabilities through `luna_invoke`:

```text
luna_search   {"query": "damage zone"}                          -> combat.zone.create
luna_describe {"id": "combat.zone.create"}
luna_invoke   {"id": "combat.zone.create", "args": {"position": [0,0,0], "half_extents": [2,1,2], "damage": 5, "period": 0.5}}
luna_invoke   {"id": "ecs.spawn", "args": {"components": {
                 "game-combat::Health": {"current": 100, "max": 100},
                 "luna-scene::Transform": {"translation": [0,0,0]},
                 "luna-logic::Tags": {"count": 1, "ids": [7,0,0,0,0,0,0,0,0,0,0,0,0,0,0]}}}}   # 7: combat.damageable in ecs.symbol.list
luna_invoke   {"id": "ecs.events", "args": {"channel": "game-combat::HitEvent", "since": 0}}
luna_invoke   {"id": "ecs.get", "args": {"entity": 4294967298}}
```

No combat-specific read capability is needed: `ecs.get`, `ecs.query` and `ecs.events` reach every reflected item. An agent can also build a zone without the capability by spawning the prefab with `scene.instantiate` and editing its components.

## 7. The zone as data

The zone is a prefab, authored as JSON and spawned by Rust, C, hot modules and agents alike (R11-32):

```json
{ "luna_scene": 1, "prefab": true, "guid": "6f1d2c0e-0b8f-4a7d-9a43-2b0d5c1e7a11",
  "entities": [
    { "id": 1, "name": "damage_zone",
      "components": {
        "luna-scene::Transform": {},
        "luna-physics-module::RigidBody": { "shape": 2, "motion_type": "static", "sensor": true, "events": ["trigger"] },
        "game-combat::DamageZone": { "damage": 5, "period": 0.5 },
        "game-combat::Inside": {},
        "luna-logic::Timer": { "remaining": 0.5, "period": 0.5, "flags": 1 } } },
    { "id": 2, "name": "zone_shape", "parent": 1,
      "components": { "luna-physics-module::Shape": {} },
      "blobs": { "luna-physics-module::shape": { "box": { "half_extents": [2, 1, 2] } } } } ] }
```

Entity references (`"shape": 2`) are scene-local ids, remapped when instantiated. Missing fields take the component's defaults.

## 8. State, time and randomness

- **State is World data.** `Health`, `Inside`, timers and tags are components; nothing lives in statics, closures or a module struct except caches the module rebuilds from the World. That is why a reload, a save game and a rollback all just work.
- **Outputs are read-only to you.** Do not write `GlobalTransform`, `PhysicsBody`, `UiRect` or another module's outputs; write its inputs (`Transform`, `Velocity`, `UiPlace`).
- **Time**: simulation reads `FixedTime` (`dt`, `step`); presentation may read `Time` and `FixedTime.alpha`. Never `Instant::now` or `SystemTime`.
- **Randomness**: `Rng` from the `luna.logic` singleton or a per-entity `Rng`; never `thread_rng` or a randomly seeded hash map.
- **Input**: simulation reads `StepInput` (actions and press counters for this step); presentation may read `KeyboardState` and `PointerState`. Bind gameplay to actions, not raw keys (R11-27).
- **Delays and sequences** are `Timer`s and `StateMachine`s, never coroutines or `await`.

## 9. Determinism and prediction

The short list (full rules in paradigm §13.4):

1. Simulation code only in `Fixed`.
2. Time from `FixedTime`, randomness from `Rng`, input from `StepInput`.
3. Side effects that must happen once (sounds, flashes, UI toasts) are intents; presentation skips records sent while `FixedTime.resimulating` is set.
4. Spawns and despawns through `Commands`; ids are deterministic for any thread count.
5. Mark simulated components `rollback`; caches and presentation state `transient`.
6. Do not predict authoritative effects (damage applied by a server).

## 10. Testing a gameplay feature

```rust
#[test]
fn entity_inside_zone_loses_health_every_half_second() {
    let mut app = test_app_with(&[&CombatModule]);          // headless: one fixed step per update
    let zone = spawn_zone(&mut app, [0.0; 3], [2.0, 1.0, 2.0], 5.0, 0.5);
    let victim = spawn_damageable(&mut app, [0.0; 3], 100.0);
    app.run_fixed_steps(61);                                // 1 s at 60 Hz plus the trigger step
    assert_eq!(app.get::<Health>(victim).unwrap().current, 90.0);
    assert_eq!(app.events::<HitEvent>().filter(|e| e.source == zone).count(), 2);
}

#[test]
fn damage_zone_is_identical_for_any_thread_count() {
    let run = |threads| in_pool(threads, || { let mut app = arena_app(); app.run_fixed_steps(600); app.snapshot_hash() });
    assert_eq!(run(1), run(8));
}
```

- Drive the real schedule with fixed steps; assert on components and channel records.
- Replays: record `StepInput` for a play session, feed it back, compare snapshot hashes.
- `check_module` and `check_capabilities` run in the module's tests (module-authoring §10).

## 11. Common mistakes

| Mistake | Why it hurts | Instead |
|---|---|---|
| Querying every entity every frame to find "new" ones (`without::<MeshInstance>()` polling) | cost grows with the world even when nothing happens | read the change log's `inserted` entries, or the producer's channel |
| Writing another module's outputs | overwritten next frame, or rejected with `DENIED` | write its inputs, or call its API or capability |
| Calling another module's Rust functions or holding its types beyond the contract | breaks on reload and swap; invisible to C and agents | data contract, API tables, capabilities |
| Keeping gameplay state in statics or a module struct | lost on reload; missing from saves and rollback | components, blobs, singletons |
| Reading the wall clock or unseeded randomness in simulation | nondeterministic, breaks replays and prediction | `FixedTime`, `Rng` |
| Coroutines or callbacks for delays | cannot be saved, rolled back or inspected | `Timer`, `StateMachine` |
| Side effects inside simulation systems | repeat on every re-simulation | send an intent, consume it in `Update` |
| Adding a tag component per frame for frequently changing state | each add or remove moves the entity between tables | `Tags` (a component write) |
| Ordering against another module's private system name | the edge breaks when that module changes | order against its exported label |
