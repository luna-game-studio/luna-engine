# Gameplay guide

How a gameplay programmer writes a feature in luna. Gameplay is modules, like every other part of the engine ([module-authoring.md](module-authoring.md)); this guide shows the gameplay side of the contract with one feature written five ways: a Rust module, a native hot module, C, a TypeScript script module, and an agent through MCP. The rules behind it are in [design/paradigm.md](../design/paradigm.md) §8, §9, §12 and §13.

The feature is built and tested: the Rust module is `examples/gameplay`, the hot module `examples/hot-gameplay`, the C program `crates/luna-capi/tests/c/gameplay.c`, the script module `examples/gameplay/scripts/combat/`, and `examples/gameplay/tests/behaviour.rs` runs one behaviour test against all five (§11). Every code block below is an excerpt of those files, and a test fails when it no longer is.

## 1. The feature

**A damage zone.** A zone is a sensor volume. Every entity tagged `combat.damageable` with a `Health` component that stands inside it loses `damage` health each time the zone's timer fires. Each hit sends a `HitEvent` intent for presentation to consume. Zones are data: anyone, an agent included, creates one by loading the zone's scene file (§8).

Data contract of module `game.combat` (component names carry the Rust crate's name; the hot module, the C program and the script module register the same names, so they are swappable implementations of one contract):

| Item | Kind | Fields |
|---|---|---|
| `luna-example-gameplay::Health` | component (input, rollback) | `current: f32`, `max: f32` |
| `luna-example-gameplay::DamageZone` | component (input) | `damage: f32` |
| `luna-example-gameplay::Inside` | component (output, rollback; `game.combat.track` adds it to a zone) | `count: u32`, `missed: u32`, `entities: [entity; 8]` (entities entering a full zone are counted in `missed`, not tracked) |
| `luna-example-gameplay::HitEvent` | channel record (intent) | `target: entity`, `source: entity`, `amount: f32`, `health: f32` (left after the hit) |

It reuses: `luna-scene::Transform`, a static sensor body (`RigidBody { sensor: true }`) and its `TriggerEvent` channel, a repeating `luna-logic::Timer` on the zone, which sets the period, and `luna-logic::Tags`.

## 2. Where the code goes

| Stage | What runs | This feature |
|---|---|---|
| `Fixed`, before `fixed.gameplay` | timers, state machines, `StepInput` (engine modules) | the zone's `Timer` ticks and sends `TimerFired` |
| `Fixed`, at `fixed.gameplay` (no `before` / `after`) | gameplay simulation | `game.combat.apply_damage`: on `TimerFired` for a zone, damage everything in `Inside`, send `HitEvent` |
| `Fixed`, after `fixed.gameplay` | physics, then transform propagation | physics sends `TriggerEvent`; `game.combat.track` (after label `luna.physics.events`) updates `Inside` |
| `Update` | presentation, per frame | a presentation module would consume `HitEvent` here (a flash, a sound), skipping records sent while resimulating; the example has none |
| `PostUpdate`, `Render` | propagation, UI, rendering | nothing |

`Fixed` is one stage that runs once per fixed step; order inside it comes from labels around the anchor `fixed.gameplay`. A gameplay system without constraints runs at the anchor: after this step's timers and input, before physics (as Unity runs script `FixedUpdate` before its physics step). Gameplay that needs this step's physics results declares `after("luna.physics.events")`. Simulated state (`Health`, `Inside`, timers) changes only in `Fixed`; presentation only in `Update`. Order between modules uses labels (`after("luna.physics.events")`), never another module's system name.

## 3. As a Rust module

The contract is POD components:

```rust
component! {
    /// Health of a damageable entity; never below zero.
    pub struct Health { pub current: f32, pub max: f32 }
    flags: ROLLBACK
}

component! {
    /// Makes a sensor a damage zone: `damage` per firing of the zone's timer.
    pub struct DamageZone { pub damage: f32 }
}

component! {
    /// The damageable entities inside a zone, the first `count` of `entities`; `missed` counts
    /// those that entered while it was full and are not tracked.
    #[derive(Default)]
    pub struct Inside { pub count: u32, pub missed: u32, pub entities: [Option<Entity>; INSIDE_MAX] }
    flags: OUTPUT | ROLLBACK
}

component! {
    /// A zone hit `target` for `amount`, leaving it `health`.
    pub struct HitEvent { pub target: Entity, pub source: Entity, pub amount: f32, pub health: f32 }
}
```

The module declares what each system reads, writes and sends; the debug guard checks it. Membership follows trigger edges and damage follows timer records, so no system scans all entities:

```rust
impl Module for CombatModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.combat", env!("CARGO_PKG_VERSION"))
            .requires("luna.physics", "^0.1")
            .requires("luna.logic", "^0.1")
            .docs_dir("examples/gameplay/docs")
    }

    fn docs(&self) -> Vec<DocFile> {
        luna_app::doc_files!("examples/gameplay/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        let health = w.register::<Health>();
        let zone = w.register::<DamageZone>();
        let inside = w.register::<Inside>();
        let tags = w.component_id::<Tags>().expect("luna.logic registers Tags");
        let hits = w.register_channel(ChannelDesc {
            record: HitEvent::descriptor(),
            capacity: 4096,
            payload_bytes: 0,
        })?;
        let damageable = w.intern(DAMAGEABLE);
        let triggers = channel(w, TriggerEvent::NAME);
        let fired = channel(w, TimerFired::NAME);
        let mut trigger_cursor = w.channel_cursor(triggers);
        let mut fired_cursor = w.channel_cursor(fired);

        // Membership follows trigger edges, never a scan of all entities.
        let track = SystemDesc {
            after: vec!["luna.physics.events".into()],
            reads: vec![tags, zone],
            writes: vec![inside],
            reads_events: vec![triggers],
            ..SystemDesc::new("game.combat.track", Stage::Fixed)
        };
        ctx.system(track, move |w, _: &mut QueryState<()>| {
            for ev in records::<TriggerEvent>(w, &mut trigger_cursor) {
                let tagged = w.get::<Tags>(ev.other).is_some_and(|t| t.has(damageable));
                if !tagged || w.get::<DamageZone>(ev.sensor).is_none() {
                    continue;
                }
                let mut set = w.get::<Inside>(ev.sensor).copied().unwrap_or_default();
                if ev.kind == TriggerEvent::ENTERED {
                    set.insert(ev.other)
                } else {
                    set.remove(ev.other)
                }
                w.insert(ev.sensor, (set,));
            }
        })?;

        // Damage on the zone's timer; hits are intents, the applied damage is data.
        let apply = SystemDesc {
            reads: vec![zone, inside],
            writes: vec![health],
            reads_events: vec![fired],
            sends: vec![hits],
            ..SystemDesc::new("game.combat.apply_damage", Stage::Fixed)
        };
        ctx.system(apply, move |w, _: &mut QueryState<()>| {
            for ev in records::<TimerFired>(w, &mut fired_cursor) {
                let (Some(z), Some(&set)) =
                    (w.get::<DamageZone>(ev.entity), w.get::<Inside>(ev.entity))
                else {
                    continue;
                };
                let amount = z.damage * ev.count as f32;
                for target in set.iter() {
                    let Some(h) = w.get_mut::<Health>(target) else {
                        continue;
                    };
                    h.current = (h.current - amount).max(0.0);
                    let hit = HitEvent {
                        target,
                        source: ev.entity,
                        amount,
                        health: h.current,
                    };
                    w.send_event(hits, bytes_of(&hit), &[])
                        .expect("a hit fits its channel");
                }
            }
        })?;
```

A system keeps its channel cursors in its closure: they are caches, rebuilt at load.

The module ships its docs in `docs/`, Markdown files whose TOML front matter between `+++` lines holds each entry's id, summary and search terms. `docs/damage_zone.md` is the operation `op.combat.damage_zone`: its front matter also holds `refs`, followed by its goal, its steps as an ordered list and a `## Example:` section whose fenced `invoke` block the docs check runs. Each component and the channel has its own file, named for the part of its id after `::`: `docs/component/Health.md`, `docs/component/DamageZone.md`, `docs/component/Inside.md` and `docs/channel/HitEvent.md`, each with its summary, its details as Markdown and its `## Example:` sections. Their fields, with their types and units, come from the registered descriptors and are never written in the files; a `## Fields` list (`` - `count`: How many are inside. ``) describes a field where that helps, and the docs check fails an item naming no field. `docs/zh-CN.docs.toml` is the directory's Chinese translation table: a TOML table per translated entry under its quoted id (`["op.combat.damage_zone"]`), here with the Chinese summary and search terms and `source`, the hash of the English it was made from; a key left out (the goal, the steps) is served in English, and a component's described field is translated as `fields.<name>`. The crate's `build.rs` lists every Markdown file of the directory and of its `component/` and `channel/` directories, and the table, with `luna_abi::docs::embed_files(&["docs"])` (`luna-abi` as a build-dependency), and `luna_app::doc_files!("examples/gameplay/docs")` embeds them natively; the web build takes the entries and their translations from the pack. The engine loads them with the module, joins each component's and channel's file with what the module registered, and serves them through `docs.search` and `docs.get`; the hot module's `docs = "docs"` names the same files beside its manifest. Its `build.rs` also writes the manifest's JSON form (`luna_data::build::json("module.toml")`), which `luna_module!` embeds, so where the module is linked no TOML is read.

## 4. As a hot module

Same data contract, same systems, built against `luna-abi` only, as a native shared library. Its manifest, `module.toml`, sits next to `libcombat.so` and holds only what the host reads before the code loads; the components and the channel are what the code registers, never listed again:

```toml
# The combat module's manifest, read by the host before the module's code loads. It sits in the
# library's directory, next to `libcombat.so`.
[module]
name = "game.combat"
version = "0.1.0"
abi = "2.5"
library = "combat"
docs = "docs"

[requires]
"luna.physics" = "^0.1"
"luna.logic" = "^0.1"
```

Systems are declared as JSON. Both run once per fixed step on the one row of the `luna-ecs::FixedTime` query (the `luna.core` singleton) and reach other entities with `get` and channels with `read_events`, as declared:

```rust
        let track = System {
            name: "game.combat.track",
            stage: "fixed",
            after: &["luna.physics.events"],
            query: once_per_step(),
            reads: &[TAGS, ZONE, INSIDE],
            writes: &[INSIDE],
            reads_events: &[TRIGGER],
            ..Default::default()
        };
        host.register_system(&track.to_json(), TRACK)?;
```

```rust
    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32> {
        // SAFETY: both queries are (`luna-ecs::FixedTime`), whose leading fields these are.
        let Some(time) = unsafe { chunk.column::<FixedTime>(0) }.first() else {
            return Ok(());
        };
        match system {
            TRACK => track(chunk.host, time.step),
            DAMAGE => apply_damage(chunk.host, time.step),
            _ => Err(status::NOT_FOUND),
        }
    }
```

- A hot module keeps no state between calls except caches: its channel cursors are statics that only skip records already read, and a record counts only in the fixed step it was sent in, so a cursor lost to a reload reads nothing twice.
- Writes are commands (`insert`, `send_event`) applied after the chunk; a system that changes one entity several times in a step keeps its own copy until then.
- A panic or a negative status faults the module, not the frame.

## 5. From C

The C program registers the same module through the C API: a manifest, the components and channel, and two declared systems:

```c
static const char TRACK[] =
    "{\"name\": \"game.combat.track\", \"stage\": \"fixed\", \"after\": [\"luna.physics.events\"],"
    "\"terms\": [{\"access\": \"read\", \"component\": \"luna-ecs::FixedTime\"}],"
    "\"reads\": [\"luna-logic::Tags\", " CONTRACT "DamageZone\", " CONTRACT "Inside\"],"
    "\"writes\": [" CONTRACT "Inside\"],"
    "\"reads_events\": [\"luna-physics-module::TriggerEvent\"]}";
```

```c
static LunaStatus combat_load(LunaApp *app, Combat *c) {
    uint64_t id;
    LunaStatus s = luna_module_begin_manifest(app, STR(MANIFEST));
    if (s == LUNA_OK) s = luna_component_register(app, STR(HEALTH), &c->health);
    if (s == LUNA_OK) s = luna_component_register(app, STR(ZONE), &c->zone);
    if (s == LUNA_OK) s = luna_component_register(app, STR(INSIDE), &c->inside);
    if (s == LUNA_OK) s = luna_events_register(app, STR(HITS), &c->hits);
    if (s == LUNA_OK) s = luna_component_id(app, STR("luna-logic::Tags"), &c->tags);
    if (s == LUNA_OK) s = luna_events_channel(app, STR("luna-physics-module::TriggerEvent"), &c->triggers);
    if (s == LUNA_OK) s = luna_events_channel(app, STR("luna-logic::TimerFired"), &c->fired);
    if (s == LUNA_OK) s = luna_symbol_intern(app, STR("combat.damageable"), &c->damageable);
    if (s == LUNA_OK) s = luna_system_register(app, STR(TRACK), track, c, &id);
    if (s == LUNA_OK) s = luna_system_register(app, STR(APPLY_DAMAGE), apply_damage, c, &id);
    if (s == LUNA_OK) s = luna_module_end(app);
    return s;
}
```

A declared system's chunk callback reads beyond its rows through its commands handle: `luna_commands_get` for components it declares reading, `luna_commands_read_events` for channels in `reads_events`, and `luna_commands_send_event` for channels in `sends`:

```c
/* Follows the step's trigger records into each zone's `Inside`. */
static LunaStatus track(void *user, const LunaChunk *chunk, LunaCommands *cmds) {
    Combat *c = user;
    FixedTime t;
    memcpy(&t, chunk->columns[0], sizeof t);
    Pending inside = {.size = sizeof(Inside)};
    LunaStatus s = each_record(cmds, c->triggers, &c->trigger_cursor, t.step, c, &inside, track_one);
    LunaStatus w = pending_write(&inside, cmds, c->inside);
    return s != LUNA_OK ? s : w;
}
```

The script host does the same on behalf of a script module (§6): it adds the script as the child module `game.combat` through the same `App::add_module` path and runs its `run` functions as these callbacks (paradigm §14).

## 6. As a TypeScript script module

Same data contract, same systems, as a script module that `luna.script` loads at runtime on every target, the web included ([scripting.md](scripting.md)). Its manifest, `scripts/combat/module.toml`, is the hot module's with `script = "combat.ts"` in place of `library` and without `abi` (scripts do not speak the C ABI), and with two more differences: the docs are the Rust module's (`docs = "../../docs"`), since the contract is, and `luna.core` is a requirement, because the systems import `FixedTime` from its contract module:

```toml
[requires]
"luna.core" = "*"
```

The contract is declared with the runtime's field types under the Rust names, and the systems take the other modules' handles from their contract modules:

```ts
import { array, channel, component, entity, f32, symbol, system, u32 } from "luna";
import type { Chunk, Entity } from "luna";
import { FixedTime } from "luna.core";
import { Tags, TimerFired } from "luna.logic";
import { TriggerEvent } from "luna.physics";

export const Health = component("luna-example-gameplay::Health", {
  current: f32, max: f32,
}, { flags: ["rollback"] });

export const DamageZone = component("luna-example-gameplay::DamageZone", { damage: f32 });

export const Inside = component("luna-example-gameplay::Inside", {
  count: u32, missed: u32, entities: array(entity, 8),
}, { flags: ["output", "rollback"] });

export const HitEvent = channel("luna-example-gameplay::HitEvent", {
  target: entity, source: entity, amount: f32, health: f32,
}, { capacity: 4096 });
```

As in the hot module, both systems run once per fixed step on the one row of the `FixedTime` query, read the step's records, look entities up with `chunk.get` and write through commands. The damage is computed in f32 (`Math.fround`), so the hits carry the Rust module's bits:

```ts
  // Damage on the zone's timer; hits are intents, the applied damage is data.
  system({
    name: "game.combat.apply_damage", stage: "fixed",
    query: { read: [FixedTime] },
    reads: [DamageZone, Inside, Health], writes: [Health],
    readsEvents: [TimerFired], sends: [HitEvent],
    run(chunk: Chunk) {
      const ev = chunk.events(TimerFired, fired);
      fired = ev.next;
      // Each target hit this step, as it will be written when the system ends.
      const hurt = new Map<Entity, { current: number; max: number }>();
      for (let i = 0; i < ev.len; i++) {
        if (ev.step(i) !== chunk.step) continue;
        const source = ev.entity(i);
        const zone = chunk.get(source, DamageZone), set = chunk.get(source, Inside);
        if (!zone || !set) continue;
        // f32 arithmetic, as the Rust module's.
        const amount = Math.fround(zone.damage * ev.count(i));
        for (const target of set.entities.slice(0, set.count)) {
          const h = hurt.get(target) ?? chunk.get(target, Health);
          if (!h) continue;
          hurt.set(target, h);
          h.current = Math.max(0, Math.fround(h.current - amount));
          chunk.send(HitEvent, { target, source, amount, health: h.current });
        }
      }
      for (const [target, h] of hurt) chunk.commands.insert(target, Health, h);
    },
  });
```

- The channel cursors are variables `load` closes over: caches, like the hot module's statics. A reload starts them at 0, and the step check keeps old records from counting again.
- The module has its own tests, `combat.test.ts` (the damage zone, health stopping at zero), which `check_script_module` runs on every built backend and the browser smoke runs in Chrome; the behaviour test of §11 runs the module on every built backend too.

## 7. By an agent

An agent sees four MCP tools and calls capabilities through `luna_invoke`. It installs the module, builds the scene from data, steps the simulation, and reads and writes the Registry with a few lines of TypeScript through `script.eval`; no combat-specific capability is needed:

```text
luna_invoke {"id": "module.load", "args": {"path": "modules/libcombat.so"}}
luna_invoke {"id": "script.eval", "args": {"code": "return luna.registry.symbol('combat.damageable');"}}
luna_invoke {"id": "scene.load", "args": {"scene": <damage_zone.scene.toml as JSON>}}   -> {"root": zone}
luna_invoke {"id": "scene.load", "args": {"scene": <a body with Health and Tags>}}
luna_invoke {"id": "physics.step", "args": {"steps": 61}}
luna_invoke {"id": "script.eval", "args": {"code": <read Health and the HitEvent records>}}
```

The eval code imports the module's handles from its contract module (`import { Health, HitEvent } from "game.combat"`) and reads every reflected item through `luna.registry` (`get`, `query`, `events`). To step deterministically, the agent pauses `luna-ecs::FixedTime` on the `luna.core` singleton (`luna.registry.set`) and advances with `physics.step`, which runs whole fixed steps of every module.

## 8. The zone as data

The zone is a scene file, `damage_zone.scene.toml`; `scene.load` spawns one zone per load from its JSON form, the same tree (`Prefab = {}` on the root keeps it as a template for `luna.scene.v1` `instantiate`):

```toml
# A damage zone: a static sensor that hurts what stands in it each time its repeating timer
# fires, every half second, with a 4 x 2 x 4 box as its shape.
[scene]
id = "56b0vwtj4b"
DamageZone = { damage = 5 }
Timer = { remaining = 0.5, period = 0.5, flags = ["repeat"] }
RigidBody = { shape = "&zone_shape", motion_type = "static", layer = 0, sensor = true }
Transform = {}

[[entity]]
name = "zone_shape"
shape = { kind = "box", half_extents = [2, 1, 2] }
```

The `[scene]` table is the zone's root and the `[[entity]]` named `zone_shape` its child holding the shape blob, which the physics codec reads as `{ kind = "box", … }`. `"&zone_shape"` names that child; loading points the field at the new entity. Components and fields go by their short names, enums and flags by their value names (`"static"`, `["repeat"]`), and fields left out take the component's default, so `Transform = {}` adds the component as it comes. The zone holds no `Inside`: that is the module's output, which `game.combat.track` adds to the zone when a body first enters it, and a scene file never holds an output.

## 9. State, time and randomness

- **State is Registry data.** `Health`, `Inside`, timers and tags are components; nothing lives in statics, closures or a module struct except caches the module rebuilds from the Registry. That is why a reload, a save game and a rollback all just work.
- **Outputs are read-only to you.** Do not write `GlobalTransform`, `PhysicsBody`, `UiRect` or another module's outputs; write its inputs (`Transform`, `Velocity`, `UiPlace`).
- **Time**: simulation reads `FixedTime` (`dt`, `step`); presentation may read `Time` and `FixedTime.alpha`. Never `Instant::now` or `SystemTime`.
- **Randomness**: `Rng` from the `luna.logic` singleton or a per-entity `Rng`; never `thread_rng` or a randomly seeded hash map.
- **Input**: simulation reads `StepInput` (actions and press counters for this step); presentation may read `KeyboardState` and `PointerState`. Bind gameplay to actions, not raw keys (R11-27).
- **Delays and sequences** are `Timer`s and `StateMachine`s, never coroutines or `await`.

## 10. Determinism and prediction

The short list (full rules in paradigm §13.4):

1. Simulation code only in `Fixed`.
2. Time from `FixedTime`, randomness from `Rng`, input from `StepInput`.
3. Side effects that must happen once (sounds, flashes, UI toasts) are intents; presentation skips records sent while `FixedTime.resimulating` is set.
4. Spawns and despawns through `Commands`; ids are deterministic for any thread count.
5. Mark simulated components `rollback`; caches and presentation state `transient`.
6. Do not predict authoritative effects (damage applied by a server).

## 11. Testing a gameplay feature

One behaviour test, written against capabilities only (`scene.load`, `physics.step` and `script.eval`), runs against every implementation:

```rust
/// Runs TypeScript through `script.eval` and returns its value.
fn eval(invoke: &mut dyn FnMut(&str, Value) -> Value, code: &str) -> Value {
    invoke("script.eval", json!({ "code": code }))["value"].take()
}

/// A 4 x 2 x 4 zone dealing 5 damage every half second hurts the damageable creature inside it
/// twice in a second, and leaves alone an untagged creature inside it and a damageable one
/// outside it.
fn damage_zone_behaviour(invoke: &mut dyn FnMut(&str, Value) -> Value) {
    // Requests served between frames must not advance the simulation; physics.step does.
    let damageable = eval(
        invoke,
        r#"
        import { FixedTime } from "luna.core";
        luna.registry.set(luna.registry.singleton("luna.core"), FixedTime, { paused: true });
        return luna.registry.symbol("combat.damageable");
        "#,
    );
    let damageable = damageable.as_u64().expect("a symbol id") as u32;

    let mut load = |scene: Value| invoke("scene.load", json!({ "scene": scene }))["root"].clone();
    let zone = load(json_of(ZONE));
    let victim = load(creature(0.0, &[damageable]));
    let untagged = load(creature(1.0, &[]));
    let outside = load(creature(10.0, &[damageable]));

    // One second at 60 Hz plus the step whose physics reports the creatures inside.
    invoke("physics.step", json!({ "steps": 61 }));

    let read = format!(
        r#"
        import {{ Health, HitEvent }} from "game.combat";
        const health = [{victim}, {untagged}, {outside}].map((e) => luna.registry.get(e, Health).current);
        const events = luna.registry.events(HitEvent, 0);
        const hits = [];
        for (let i = 0; i < events.len; i++) {{
          hits.push([events.target(i), events.source(i), events.amount(i), events.health(i)]);
        }}
        return {{ health, hits }};
        "#
    );
    let got = eval(invoke, &read);
    assert_eq!(got["health"], json!([90, 100, 100]), "{got}");
    let [victim, zone] = [victim, zone].map(|e| e.as_u64().unwrap());
    assert_eq!(
        got["hits"],
        json!([[victim, zone, 5, 95], [victim, zone, 5, 90]])
    );
}
```

Each implementation only supplies `invoke`: the Rust module, the hot module and the script module through `App::invoke`, the C program and the agent through `luna_invoke` over the MCP bridge. Each App adds the script host with `script.eval` on (the C program with `luna_app_add_module(app, "luna.script")` and `ScriptSettings.eval` set to 1).

```rust
/// Runs the behaviour on a started App.
fn through_app(mut app: App) {
    app.update();
    damage_zone_behaviour(&mut |id, args| {
        app.invoke(id, args.clone())
            .unwrap_or_else(|e| panic!("{id} {args}: {e}"))
    });
}

#[test]
fn the_static_module_passes_the_damage_zone_behaviour() {
    let mut app = engine();
    app.add_module(luna_example_gameplay::CombatModule).unwrap();
    through_app(app);
}
```

The script module runs the same behaviour once per backend this build has (QuickJS-NG natively):

```rust
#[test]
fn the_script_module_passes_the_damage_zone_behaviour_on_every_backend() {
    for backend in luna_script::testing::backends() {
        luna_script::testing::with_backend(backend, || through_app(script_app()));
    }
}
```

- Drive the real schedule with fixed steps; assert on components and channel records.
- Replays: record `StepInput` for a play session, feed it back, compare snapshot hashes.
- `check_module`, `check_capabilities` and `check_docs` run in the module's tests (module-authoring §10).

## 12. Common mistakes

| Mistake | Why it hurts | Instead |
|---|---|---|
| Querying every entity every frame to find "new" ones (`without::<MeshInstance>()` polling) | cost grows with the Registry even when nothing happens | read the change log's `inserted` entries, or the producer's channel |
| Writing another module's outputs | overwritten next frame, or rejected with `DENIED` | write its inputs, or call its API or capability |
| Calling another module's Rust functions or holding its types beyond the contract | breaks on reload and swap; invisible to C and agents | data contract, API tables, capabilities |
| Keeping gameplay state in statics or a module struct | lost on reload; missing from saves and rollback | components, blobs, singletons |
| Reading the wall clock or unseeded randomness in simulation | nondeterministic, breaks replays and prediction | `FixedTime`, `Rng` |
| Coroutines or callbacks for delays | cannot be saved, rolled back or inspected | `Timer`, `StateMachine` |
| Side effects inside simulation systems | repeat on every re-simulation | send an intent, consume it in `Update` |
| Adding a tag component per frame for frequently changing state | each add or remove moves the entity between tables | `Tags` (a component write) |
| Ordering against another module's private system name | the edge breaks when that module changes | order against its exported label |
