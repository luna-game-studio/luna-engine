//! luna-engine facade: re-exports the engine crates and runs an [`App`] on the platform loop.

pub use luna_agent_link::AgentLink;
pub use luna_app::{
    App, CapabilityDesc, Effects, Example, LinkedModule, Module, ModuleContext, ModuleError,
    ModuleManifest, Plugin,
};
pub use luna_ecs::{
    Commands, Component, Entity, QueryState, Schedule, Stage, SystemDesc, World, component,
};
pub use luna_platform::{Actions, Input, InputEvent, KeyCode, MouseButton, Services, Time, Window};
pub use luna_platform_module::{PlatformFrame, PlatformHost, PlatformModule};
pub use {
    luna_agent_link, luna_app, luna_ecs, luna_logic, luna_platform, luna_platform_module,
    luna_renderer, luna_scene, luna_script, luna_ui, luna_video,
};

/// Runs one frame: hands `frame` to `luna.platform` (which publishes it in `First`), runs the
/// schedule and the invoke boundary. Returns false once something requested exit
/// (`luna_platform_module::request_exit`).
pub fn step(app: &mut App, frame: PlatformFrame) -> bool {
    luna_platform_module::hand(&app.world, frame);
    app.update();
    !luna_platform_module::exit_requested(&app.world)
}

struct Runner {
    app: App,
    host: Option<std::sync::Arc<PlatformHost>>,
}

impl luna_platform::PlatformApp for Runner {
    fn init(&mut self, platform: &mut luna_platform::Platform) {
        let window = platform.window().clone();
        let host = PlatformHost::new(Some(window), platform.services().clone());
        luna_platform_module::attach(&self.app.world, &host);
        self.host = Some(host);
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

/// Opens the main window and drives `app` once per frame until something requests exit.
/// Natively this blocks; on wasm32 it returns and the browser drives the frames.
pub fn run(app: App) -> Result<(), luna_platform::PlatformError> {
    luna_platform::init_logging();
    luna_platform::run(Runner { app, host: None })
}

/// Runs `app` like [`run`] after adding the module crates its web build links in, in order
/// (dependencies first): the one list of an App's linked source modules. They are part of the
/// build, so one that fails to add is a bug of the build and panics.
pub fn run_web(mut app: App, linked: &[LinkedModule]) -> Result<(), luna_platform::PlatformError> {
    luna_platform::init_logging();
    if let Err(e) = app.add_linked_modules(linked) {
        panic!("adding the linked modules: {e}");
    }
    run(app)
}
