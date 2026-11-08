use luna::{App, AppExit, Input, Stage, Time, step};
use luna_platform::Instant;

#[derive(Default)]
struct Seen {
    frames: u32,
    last_delta: f32,
}

#[test]
fn step_publishes_input_and_time_then_runs_the_schedule() {
    let mut app = App::new();
    app.world.insert_resource(Seen::default());
    app.schedule
        .add_system(Stage::Update, "watch", |w: &mut luna::World| {
            let delta = w.resource::<Time>().unwrap().delta_secs();
            assert!(w.resource::<Input>().is_some());
            let seen = w.resource_mut::<Seen>().unwrap();
            seen.frames += 1;
            seen.last_delta = delta;
        });
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + std::time::Duration::from_millis(16));
    assert!(step(&mut app, &mut Input::default(), &time));
    assert!(step(&mut app, &mut Input::default(), &time));
    let seen = app.world.resource::<Seen>().unwrap();
    assert_eq!(seen.frames, 2);
    assert!((seen.last_delta - 0.016).abs() < 1e-6);
}

#[test]
fn step_reports_exit_once_a_system_requests_it() {
    let mut app = App::new();
    app.schedule
        .add_system(Stage::Last, "quit", |w: &mut luna::World| {
            w.insert_resource(AppExit)
        });
    let time = Time::new(Instant::now());
    assert!(!step(&mut app, &mut Input::default(), &time));
}

#[test]
fn step_writes_the_frame_clock_to_the_time_singleton_which_drives_the_fixed_steps() {
    let mut app = App::new();
    app.schedule
        .add_system(Stage::FixedUpdate, "sim", |_: &mut luna::World| {});
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + std::time::Duration::from_millis(50));
    step(&mut app, &mut Input::default(), &time);
    let core = app.world.find_singleton(luna::luna_app::CORE).unwrap();
    let clock = *app.world.get::<luna::luna_ecs::Time>(core).unwrap();
    assert_eq!((clock.delta, clock.frame), (0.05, 1));
    let fixed = app.world.get::<luna::luna_ecs::FixedTime>(core).unwrap();
    assert_eq!(fixed.step, 3, "50 ms holds three 1/60 s steps");
}
