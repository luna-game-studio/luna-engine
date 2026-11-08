use std::time::Duration;

use luna_app::App;
use luna_ecs::{FixedTime, Stage};
use luna_platform::{Input, Instant, KeyCode, Time};
use luna_platform_module::{PlatformFrame, PlatformModule};

fn app() -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app
}

fn ticked(ms: u64) -> Time {
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + Duration::from_millis(ms));
    time
}

#[test]
fn a_handed_frame_publishes_input_and_time_and_writes_the_frame_clock() {
    let mut app = app();
    let mut input = Input::default();
    input.keys.press(KeyCode::KeyW);
    app.world.insert_resource(PlatformFrame {
        input: Some(input),
        time: ticked(20),
    });
    app.update();
    assert!(
        app.world
            .resource::<Input>()
            .unwrap()
            .keys
            .pressed(KeyCode::KeyW)
    );
    assert_eq!(app.world.resource::<Time>().unwrap().frame, 1);
    let core = app.world.find_singleton(luna_app::CORE).unwrap();
    let clock = *app.world.get::<luna_ecs::Time>(core).unwrap();
    assert_eq!((clock.delta, clock.frame), (0.02, 1));
}

#[test]
fn the_frame_clock_drives_the_fixed_steps() {
    let mut app = app();
    app.world.insert_resource(PlatformFrame {
        input: None,
        time: ticked(50),
    });
    app.with_module("luna.platform", |ctx| {
        ctx.add_system(Stage::Fixed, "luna.platform.test_fixed", |_| {});
    })
    .unwrap();
    app.update();
    let core = app.world.find_singleton(luna_app::CORE).unwrap();
    let fixed = app.world.get::<FixedTime>(core).unwrap();
    assert_eq!(fixed.step, 3, "50 ms holds three 1/60 s steps");
}

#[test]
fn without_a_handed_input_the_last_one_carries_over_with_held_keys() {
    let mut app = app();
    let mut input = Input::default();
    input.keys.press(KeyCode::KeyW);
    let time = ticked(16);
    app.world.insert_resource(PlatformFrame {
        input: Some(input),
        time,
    });
    app.update();
    app.world
        .insert_resource(PlatformFrame { input: None, time });
    app.update();
    let input = app.world.resource::<Input>().unwrap();
    assert!(input.keys.pressed(KeyCode::KeyW));
    assert!(!input.keys.just_pressed(KeyCode::KeyW), "a new frame began");
}

#[test]
fn a_disabled_platform_module_publishes_no_input() {
    let mut app = app();
    app.disable_module("luna.platform").unwrap();
    let mut input = Input::default();
    input.keys.press(KeyCode::KeyW);
    app.world.insert_resource(PlatformFrame {
        input: Some(input),
        time: ticked(16),
    });
    app.update();
    assert!(app.world.resource::<Input>().is_none());
    assert!(app.world.resource::<Time>().is_none());
}
