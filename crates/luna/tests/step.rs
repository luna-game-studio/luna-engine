use luna::{
    App, AppExit, Input, Module, ModuleContext, ModuleError, ModuleManifest, Stage, Time, World,
    step,
};
use luna_platform::Instant;

type Run = Box<dyn FnMut(&mut World) + Send>;

/// A module with one exclusive system, the way a game adds its frame code.
struct OneSystem(Stage, Option<Run>);

impl Module for OneSystem {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.one_system", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let mut run = self.1.take().expect("loaded once");
        ctx.add_system(self.0, "test.one_system.run", move |w| run(w));
        Ok(())
    }
}

fn with_system(stage: Stage, run: impl FnMut(&mut World) + Send + 'static) -> App {
    let mut app = App::new();
    app.add_module(OneSystem(stage, Some(Box::new(run))))
        .unwrap();
    app
}

#[derive(Default)]
struct Seen {
    frames: u32,
    last_delta: f32,
}

#[test]
fn step_publishes_input_and_time_then_runs_the_schedule() {
    let mut app = with_system(Stage::Update, |w| {
        let delta = w.resource::<Time>().unwrap().delta_secs();
        assert!(w.resource::<Input>().is_some());
        let seen = w.resource_mut::<Seen>().unwrap();
        seen.frames += 1;
        seen.last_delta = delta;
    });
    app.world.insert_resource(Seen::default());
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
    let mut app = with_system(Stage::Last, |w| w.insert_resource(AppExit));
    let time = Time::new(Instant::now());
    assert!(!step(&mut app, &mut Input::default(), &time));
}

#[test]
fn step_writes_the_frame_clock_to_the_time_singleton_which_drives_the_fixed_steps() {
    let mut app = with_system(Stage::Fixed, |_| {});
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
