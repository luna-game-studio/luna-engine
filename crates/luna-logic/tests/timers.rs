use luna_app::App;
use luna_ecs::{Entity, EventCursor, World};
use luna_logic::*;
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(LogicModule).unwrap();
    app
}

/// (entity, count, step) of every `TimerFired` after the cursor.
fn fired(world: &World, cursor: &mut EventCursor) -> Vec<(Entity, u32, u64)> {
    world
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
    let zone = app.world.spawn((Timer::repeating(0.5),));
    let mut cursor = app.world.channel_cursor(timer_channel(&app.world));
    for _ in 0..61 {
        app.update();
    }
    assert_eq!(
        fired(&app.world, &mut cursor),
        [(zone, 1, 30), (zone, 1, 60)]
    );
    assert_eq!(app.world.get::<Timer>(zone).unwrap().fired, 2);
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
                app.world.spawn((t,));
            }
            let mut cursor = app.world.channel_cursor(timer_channel(&app.world));
            let mut all = Vec::new();
            for _ in 0..20 {
                app.update();
                all.extend(fired(&app.world, &mut cursor));
            }
            all
        })
    };
    let one = run(1);
    assert!(one.len() > 100_000, "{}", one.len());
    assert!(one == run(8));
}

#[test]
fn agents_spawn_timers_and_read_their_records_through_the_generic_ecs_capabilities() {
    let mut app = app();
    let timer = json!({"remaining": 2, "period": 2, "flags": TIMER_STEPS | TIMER_REPEAT});
    let spawned = app
        .invoke(
            "ecs.spawn",
            json!({"components": {"luna-logic::Timer": timer}}),
        )
        .unwrap();
    for _ in 0..4 {
        app.update();
    }
    let read = app
        .invoke(
            "ecs.event.read",
            json!({"channel": "luna-logic::TimerFired"}),
        )
        .unwrap();
    let events = read["events"].as_array().unwrap();
    let steps: Vec<_> = events.iter().map(|e| e["step"].clone()).collect();
    assert_eq!(steps, [json!(2), json!(4)]);
    assert_eq!(events[1]["record"]["entity"], spawned["entity"]);
    assert_eq!(events[1]["record"]["fired"], json!(2));
}

#[test]
fn a_paused_timer_does_not_tick_and_a_one_shot_timer_fires_once() {
    let mut app = app();
    let paused = app.world.spawn((Timer {
        flags: TIMER_PAUSED,
        ..Timer::once(0.0)
    },));
    let once = app.world.spawn((Timer {
        flags: TIMER_STEPS,
        ..Timer::once(2.0)
    },));
    let mut cursor = app.world.channel_cursor(timer_channel(&app.world));
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(fired(&app.world, &mut cursor), [(once, 1, 2)]);
    assert_eq!(app.world.get::<Timer>(paused).unwrap().fired, 0);
    assert_ne!(app.world.get::<Timer>(once).unwrap().flags & TIMER_DONE, 0);
}

#[test]
fn the_logic_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(app, LOGIC).unwrap();
}
