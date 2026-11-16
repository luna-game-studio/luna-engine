//! The timing gates of `game.combat` as a script module, run in release and pinned:
//! `taskset -c 0-11 cargo test --release -p luna-example-gameplay --features luna-script/jit --test gate -- --ignored --nocapture`.
//!
//! 1,000 damage zones hold five damageable creatures each. Every fixed step a Rust system sends
//! what physics and timers would: one creature leaves each zone and enters it again (2,000
//! trigger events, which `game.combat.track` turns into 1,000 written `Inside`s), and each
//! zone's timer fires twice (2,000 events, which `game.combat.apply_damage` turns into 10,000
//! hits on 5,000 creatures). The step is timed with the module compiled, through the typed
//! tier, interpreted on QuickJS-NG, and without it; the two systems' time is the step's less the
//! step without them. The typed tier's gate steps its three Apps in turn.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{Entity, QueryState, Stage, SystemDesc};

const ZONES: usize = 1000;
/// Creatures inside each zone.
const INSIDE: usize = 5;
/// Times each zone's timer fires in a step.
const FIRES: usize = 2;
const DAMAGE: f32 = 0.25;

fn engine() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_logic::LogicModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    app.add_module(luna_script::ScriptHost).unwrap();
    app
}

fn script_app() -> App {
    let mut app = engine();
    luna_script::load(&mut app, "scripts/combat/module.toml").unwrap();
    app
}

/// Each zone with the creature that leaves it and enters it again.
type Pairs = Arc<Mutex<Vec<(Entity, Entity)>>>;

/// Sends, before the combat systems run, the step's trigger and timer events: it is loaded
/// before `game.combat`, and it is one of the systems `track` runs after.
struct Feed(Pairs);

impl Module for Feed {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.feed", "1.0.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        let channel = |name: &str| w.channel_id(name).expect("physics and logic are loaded");
        let triggers = channel("luna-physics-module::TriggerEvent");
        let fired = channel("luna-logic::TimerFired");
        let desc = SystemDesc {
            labels: vec!["luna.physics.events".into()],
            sends: vec![triggers, fired],
            ..SystemDesc::new("t.feed.send", Stage::Fixed)
        };
        let pairs = self.0.clone();
        ctx.system(desc, move |w, _: &mut QueryState<()>| {
            for (zone, mover) in pairs.lock().unwrap().iter() {
                // step, sensor, other, sub_shape_other, kind: exited (1), then entered (0).
                for kind in [1u32, 0] {
                    let mut record = [0u8; 32];
                    record[8..16].copy_from_slice(&zone.to_bits().to_ne_bytes());
                    record[16..24].copy_from_slice(&mover.to_bits().to_ne_bytes());
                    record[28..32].copy_from_slice(&kind.to_ne_bytes());
                    w.send_event(triggers, &record, &[]).unwrap();
                }
                // entity, count, fired.
                for _ in 0..FIRES {
                    let mut record = [0u8; 16];
                    record[..8].copy_from_slice(&zone.to_bits().to_ne_bytes());
                    record[8..12].copy_from_slice(&1u32.to_ne_bytes());
                    w.send_event(fired, &record, &[]).unwrap();
                }
            }
        })?;
        Ok(())
    }
}

/// The components `game.combat` registers, without its systems.
struct Parts;

impl Module for Parts {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.parts", "1.0.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        w.register::<luna_example_gameplay::Health>();
        w.register::<luna_example_gameplay::DamageZone>();
        w.register::<luna_example_gameplay::Inside>();
        Ok(())
    }
}

/// Spawns an entity with the components' bytes, by name.
fn spawn(app: &mut App, parts: &[(&str, &[u8])]) -> Entity {
    let id = |name: &str| app.registry.component_id_by_name(name).expect(name);
    let parts: Vec<_> = parts.iter().map(|(n, b)| (id(n), *b)).collect();
    app.registry.spawn_raw(&parts).unwrap()
}

/// The median time of a fixed step in milliseconds over `steps` steps, after three, with
/// `game.combat` from `library`, interpreted (`None`), or absent (`combat` false); and the
/// health the first creature is left with.
fn step_ms(combat: bool, library: Option<&Path>, steps: usize) -> (f64, f32) {
    let (mut app, first) = combat_app(combat, library);
    for _ in 0..3 {
        step(&mut app);
    }
    let times: Vec<f64> = (0..steps).map(|_| step(&mut app)).collect();
    (median(times), left(&app, first))
}

/// The milliseconds one fixed step of `app` takes.
#[allow(clippy::disallowed_methods)] // a timing gate reads the wall clock
fn step(app: &mut App) -> f64 {
    let t = Instant::now();
    app.run_fixed(1);
    t.elapsed().as_secs_f64() * 1e3
}

fn median(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// The health `first` has left.
fn left(app: &App, first: Entity) -> f32 {
    let id = app
        .registry
        .component_id_by_name("luna-example-gameplay::Health");
    let p = app.registry.get_raw(first, id.unwrap()).unwrap();
    // SAFETY: a `Health` is two `f32`s, the first its `current`.
    unsafe { p.cast::<f32>().read_unaligned() }
}

/// The App the gates step: the zones and creatures, with `game.combat` (from `library` when
/// there is one) or without it; and the first creature.
fn combat_app(combat: bool, library: Option<&Path>) -> (App, Entity) {
    let mut app = engine();
    let pairs = Pairs::default();
    app.add_module(Feed(pairs.clone())).unwrap();
    if let Some(l) = library {
        let library = luna_script::Library::File(l.to_path_buf());
        luna_script::add_library(&mut app, "game.combat", library);
    }
    if combat {
        luna_script::load(&mut app, "scripts/combat/module.toml").unwrap();
    } else {
        app.add_module(Parts).unwrap();
    }
    let damageable = app.registry.intern("combat.damageable");
    let mut tags = [0u8; 64];
    tags[..4].copy_from_slice(&1u32.to_ne_bytes());
    tags[4..8].copy_from_slice(&damageable.0.to_ne_bytes());
    let health = [1.0e6f32.to_ne_bytes(), 1.0e6f32.to_ne_bytes()].concat();
    let mut first = None;
    for _ in 0..ZONES {
        let mut mover = None;
        let mut inside = vec![0u8; 72];
        inside[..4].copy_from_slice(&(INSIDE as u32).to_ne_bytes());
        for k in 0..INSIDE {
            let e = spawn(
                &mut app,
                &[
                    ("luna-example-gameplay::Health", &health),
                    ("luna-logic::Tags", &tags),
                ],
            );
            inside[8 + 8 * k..16 + 8 * k].copy_from_slice(&e.to_bits().to_ne_bytes());
            first.get_or_insert(e);
            mover.get_or_insert(e);
        }
        let zone = spawn(
            &mut app,
            &[
                ("luna-example-gameplay::DamageZone", &DAMAGE.to_ne_bytes()),
                ("luna-example-gameplay::Inside", &inside),
            ],
        );
        pairs
            .lock()
            .unwrap()
            .push((zone, mover.expect("a creature")));
    }
    if combat {
        assert_eq!(app.module_state("game.combat"), Some(ModuleState::Enabled));
    }
    (app, first.expect("a creature"))
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn game_combat_s_two_systems_with_1000_zones_and_10000_hits_a_step_run_at_least_10x_faster_compiled_than_on_quickjs()
 {
    let built = luna_script::testing::build_library(script_app, "scripts/combat").unwrap();
    let report = built.output.report.json();
    assert_eq!(report["compiled"], 2, "{report:#}");
    const STEPS: usize = 30;
    let calls = luna_script::testing::compiled_calls();
    let (compiled, left) = step_ms(true, Some(&built.library), STEPS);
    let ran = luna_script::testing::compiled_calls() - calls;
    assert_eq!(ran, 2 * (STEPS as u64 + 3), "calls that ran compiled");
    // Every step hits every creature of a zone as often as its timer fires.
    let hit = 1.0e6 - (STEPS + 3) as f32 * FIRES as f32 * DAMAGE;
    assert_eq!(left, hit);
    let (interpreted, left) = step_ms(true, None, STEPS);
    assert_eq!(left, hit);
    let (without, left) = step_ms(false, None, STEPS);
    assert_eq!(left, 1.0e6);
    let (c, i) = (compiled - without, interpreted - without);
    println!(
        "game.combat, {ZONES} zones and {} hits a step: compiled {compiled:.3} ms a step, \
         QuickJS-NG {interpreted:.3} ms, without the module {without:.3} ms; its two systems \
         {c:.3} ms compiled, {i:.3} ms on QuickJS-NG ({:.1}x)",
        ZONES * INSIDE * FIRES,
        i / c
    );
    assert!(i >= 10.0 * c, "compiled {c:.3} ms, QuickJS-NG {i:.3} ms");
}

#[test]
#[ignore = "timing gate: release build, pinned, with --features luna-script/jit"]
fn game_combat_s_systems_through_the_typed_tier_take_at_most_1_5x_the_compiled_form() {
    use luna_script::testing::{Jit, compiled_calls, with_jit};
    let built = luna_script::testing::build_library(script_app, "scripts/combat").unwrap();
    const STEPS: usize = 30;
    let (mut compiled, first_c) = combat_app(true, Some(&built.library));
    let (mut tier, first_t) = with_jit(Jit::Wait, || combat_app(true, None));
    let (mut without, _) = combat_app(false, None);
    // The three take turns a step at a time, so a change of the machine's load reaches each.
    let (mut times, mut ran) = ([Vec::new(), Vec::new(), Vec::new()], 0);
    for k in 0..STEPS + 3 {
        let c = step(&mut compiled);
        let calls = compiled_calls();
        let t = step(&mut tier);
        ran += compiled_calls() - calls;
        let w = step(&mut without);
        if k >= 3 {
            times[0].push(c);
            times[1].push(t);
            times[2].push(w);
        }
    }
    // None in a build without the typed tier (`--features luna-script/jit` is missing).
    assert_eq!(
        ran,
        2 * (STEPS as u64 + 3),
        "calls that ran the typed tier's code"
    );
    let hit = 1.0e6 - (STEPS + 3) as f32 * FIRES as f32 * DAMAGE;
    assert_eq!((left(&compiled, first_c), left(&tier, first_t)), (hit, hit));
    let [compiled, tier, without] = times.map(median);
    let (c, t) = (compiled - without, tier - without);
    println!(
        "game.combat, {ZONES} zones and {} hits a step: typed tier {tier:.3} ms a step, \
         compiled {compiled:.3} ms, without the module {without:.3} ms; its two systems \
         {t:.3} ms through the typed tier, {c:.3} ms compiled ({:.2}x)",
        ZONES * INSIDE * FIRES,
        t / c
    );
    // As built 1.25x (1.25 to 1.26x in three runs, the forms stepped in turn) on the Intel
    // Core i5-14490F, pinned to threads 0-11, at load average 9.
    assert!(t <= 1.5 * c, "typed tier {t:.3} ms, compiled {c:.3} ms");
}
