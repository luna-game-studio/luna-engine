use std::sync::{Arc, Mutex};

use luna::{
    App, Module, ModuleContext, ModuleError, ModuleManifest, PlatformFrame, PlatformModule,
    Registry, Stage, Time, step,
};
use luna_platform::Instant;

type Run = Box<dyn FnMut(&mut Registry) + Send>;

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

fn with_system(stage: Stage, run: impl FnMut(&mut Registry) + Send + 'static) -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app.add_module(OneSystem(stage, Some(Box::new(run))))
        .unwrap();
    app
}

fn frame(time: Time) -> PlatformFrame {
    PlatformFrame {
        events: vec![],
        time,
    }
}

#[derive(Default)]
struct Seen {
    frames: u32,
    last_delta: f32,
}

#[test]
fn step_publishes_input_and_time_then_runs_the_schedule() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let shared = seen.clone();
    let mut app = with_system(Stage::Update, move |w| {
        let core = w.find_singleton(luna::luna_app::CORE).unwrap();
        let delta = w.get::<luna::luna_ecs::Time>(core).unwrap().delta as f32;
        let platform = w
            .find_singleton(luna::luna_platform_module::PLATFORM)
            .unwrap();
        assert!(
            w.get::<luna::luna_platform_module::PointerState>(platform)
                .is_some()
        );
        let mut seen = shared.lock().unwrap();
        seen.frames += 1;
        seen.last_delta = delta;
    });
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + std::time::Duration::from_millis(16));
    assert!(step(&mut app, frame(time)));
    assert!(step(&mut app, frame(time)));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.frames, 2);
    assert!((seen.last_delta - 0.016).abs() < 1e-6);
}

#[test]
fn step_reports_exit_once_a_system_requests_it() {
    let mut app = with_system(Stage::Last, |w| luna::luna_platform_module::request_exit(w));
    let time = Time::new(Instant::now());
    assert!(!step(&mut app, frame(time)));
}

#[test]
fn the_facade_hands_frames_over_and_calls_no_ui_function() {
    assert!(!include_str!("../src/lib.rs").contains("luna_ui::"));
}
