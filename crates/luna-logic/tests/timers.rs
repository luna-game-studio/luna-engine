use luna_app::App;
use luna_ecs::{Entity, EventCursor, Registry};
use luna_logic::*;

fn app() -> App {
    let mut app = App::new();
    app.add_module(LogicModule).unwrap();
    app
}

/// (entity, count, step) of every `TimerFired` after the cursor.
fn fired(registry: &Registry, cursor: &mut EventCursor) -> Vec<(Entity, u32, u64)> {
    registry
        .read_events(cursor)
        .unwrap()
        .map(|ev| {
            let r = TimerFired::from_bytes(ev.record);
            (r.entity, r.count, ev.step)
        })
        .collect()
}

#[test]
fn a_repeating_half_second_timer_fires_every_thirty_steps_at_60_hz() {
    let mut app = app();
    let zone = app.registry.spawn((Timer::repeating(0.5),));
    let mut cursor = app.registry.channel_cursor(timer_channel(&app.registry));
    for _ in 0..61 {
        app.update();
    }
    assert_eq!(
        fired(&app.registry, &mut cursor),
        [(zone, 1, 30), (zone, 1, 60)]
    );
    assert_eq!(app.registry.get::<Timer>(zone).unwrap().fired, 2);
}

#[test]
fn timers_fire_on_the_same_step_at_1_and_8_threads() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let mut app = app();
            for i in 0..40_000u32 {
                let t = match i % 3 {
                    0 => Timer::repeating(0.05 + (i % 11) as f32 * 0.01),
                    1 => Timer::once(0.1 + (i % 13) as f32 * 0.02),
                    _ => Timer {
                        flags: TIMER_STEPS | TIMER_REPEAT,
                        ..Timer::repeating((1 + i % 7) as f32)
                    },
                };
                app.registry.spawn((t,));
            }
            let mut cursor = app.registry.channel_cursor(timer_channel(&app.registry));
            let mut all = Vec::new();
            for _ in 0..20 {
                app.update();
                all.extend(fired(&app.registry, &mut cursor));
            }
            all
        })
    };
    let one = run(1);
    assert!(one.len() > 100_000, "{}", one.len());
    assert!(one == run(8));
}

#[test]
fn a_paused_timer_does_not_tick_and_a_one_shot_timer_fires_once() {
    let mut app = app();
    let paused = app.registry.spawn((Timer {
        flags: TIMER_PAUSED,
        ..Timer::once(0.0)
    },));
    let once = app.registry.spawn((Timer {
        flags: TIMER_STEPS,
        ..Timer::once(2.0)
    },));
    let mut cursor = app.registry.channel_cursor(timer_channel(&app.registry));
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(fired(&app.registry, &mut cursor), [(once, 1, 2)]);
    assert_eq!(app.registry.get::<Timer>(paused).unwrap().fired, 0);
    assert_ne!(
        app.registry.get::<Timer>(once).unwrap().flags & TIMER_DONE,
        0
    );
}

#[test]
fn the_logic_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(app, LOGIC).unwrap();
}
