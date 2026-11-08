//! luna-engine facade: re-exports the engine crates and runs an [`App`] on the platform loop.

pub use luna_agent_link::AgentLink;
pub use luna_app::{
    App, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError, ModuleManifest,
    Plugin,
};
pub use luna_ecs::{
    Commands, Component, Entity, QueryState, Schedule, Stage, SystemDesc, World, component,
};
pub use luna_platform::{Actions, Input, InputEvent, KeyCode, MouseButton, Services, Time, Window};
pub use luna_platform_module::{AppExit, MainWindow, PlatformFrame, PlatformModule};
pub use {
    luna_agent_link, luna_app, luna_ecs, luna_logic, luna_platform, luna_platform_module,
    luna_renderer, luna_scene, luna_ui,
};

/// Runs one frame: hands `frame` to `luna.platform` (which publishes it in `First`), runs the
/// schedule and serves pending agent requests. Returns false once a system requested exit.
pub fn step(app: &mut App, frame: PlatformFrame) -> bool {
    app.world.insert_resource(frame);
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
        let frame = PlatformFrame {
            events: std::mem::take(&mut platform.input_mut().events),
            time: *platform.time(),
        };
        if !step(&mut self.app, frame) {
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
