//! luna-engine facade: re-exports the engine crates and runs an [`App`] on the platform loop.

use std::sync::Arc;

mod platform_module;
pub use platform_module::PlatformModule;

pub use luna_agent_link::AgentLink;
pub use luna_app::{
    App, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError, ModuleManifest,
    Plugin,
};
pub use luna_ecs::{
    Commands, Component, Entity, QueryState, Schedule, Stage, SystemDesc, World, component,
};
pub use luna_platform::{Actions, Input, InputEvent, KeyCode, MouseButton, Services, Time, Window};
pub use {
    luna_agent_link, luna_app, luna_ecs, luna_logic, luna_platform, luna_renderer, luna_scene,
    luna_ui,
};

/// Insert this resource to stop the platform loop after the current frame.
pub struct AppExit;

/// The window the App renders to, published as a World resource.
pub struct MainWindow(pub Arc<Window>);

/// Runs one frame: applies input queued through [`Services`] (agents' simulated input) to
/// `input`, updates the [`Actions`] resource, publishes `Input` and `Time` as resources, writes
/// `Time` to the `luna-ecs::Time` component of the `luna.core` singleton, publishes the main window's
/// logical size to the UI screen roots, runs the schedule and serves pending agent
/// requests. Returns false once a system requested exit.
pub fn step(app: &mut App, input: &mut Input, time: &Time) -> bool {
    if let Some(services) = app.world.resource::<Services>() {
        for event in services.take_input() {
            input.apply(event);
        }
    }
    if let Some(actions) = app.world.resource_mut::<Actions>() {
        actions.update(input);
    }
    if let Some(recent) = app.world.resource_mut::<platform_module::RecentInput>() {
        recent.record(&input.events);
    }
    app.world.insert_resource(input.clone());
    app.world.insert_resource(*time);
    let core = app.world.singleton(luna_app::CORE);
    let clock = luna_ecs::Time {
        delta: time.delta.as_secs_f64(),
        elapsed: time.elapsed.as_secs_f64(),
        frame: time.frame,
    };
    app.world.insert(core, (clock,));
    if let Some(MainWindow(window)) = app.world.resource::<MainWindow>() {
        let (size, scale) = (window.inner_size(), window.scale_factor() as f32);
        let logical = [size.width as f32 / scale, size.height as f32 / scale];
        luna_ui::set_screen_size(&mut app.world, logical, scale);
    }
    app.update();
    luna_agent_link::pump(app);
    app.world.resource::<AppExit>().is_none()
}

struct Runner {
    app: App,
}

impl luna_platform::PlatformApp for Runner {
    fn init(&mut self, platform: &mut luna_platform::Platform) {
        let window = platform.window().clone();
        self.app
            .world
            .insert_resource(luna_renderer::RenderWindow(window.clone()));
        self.app.world.insert_resource(MainWindow(window));
        self.app.world.insert_resource(platform.services().clone());
    }

    fn frame(&mut self, platform: &mut luna_platform::Platform) {
        let time = *platform.time();
        if !step(&mut self.app, platform.input_mut(), &time) {
            platform.exit();
        }
    }
}

/// Opens the main window and drives `app` once per frame until [`AppExit`] is inserted.
/// Natively this blocks; on wasm32 it returns and the browser drives the frames.
pub fn run(app: App) -> Result<(), luna_platform::PlatformError> {
    luna_platform::init_logging();
    luna_platform::run(Runner { app })
}
