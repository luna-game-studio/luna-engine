//! luna-engine facade: re-exports the engine crates, builds an [`App`] from a project file or a
//! pack and runs it on the platform loop, the asset tool (`luna-asset`) and the module tool
//! (`luna-module`).

#[cfg(not(target_arch = "wasm32"))]
mod module_tool;
mod project;
#[cfg(not(target_arch = "wasm32"))]
mod tool;

pub use luna_scene::Package;
#[cfg(not(target_arch = "wasm32"))]
pub use module_tool::module_tool;
pub use project::{AddLinked, AddModule, Fonts, Linked, Project, modules, run_project};
#[cfg(not(target_arch = "wasm32"))]
pub use tool::asset_tool;

pub use luna_agent_link::AgentLink;
pub use luna_app::{
    App, CapabilityDesc, Effects, Example, LinkedModule, Module, ModuleContext, ModuleError,
    ModuleManifest, Plugin,
};
pub use luna_ecs::{
    Commands, Component, Entity, QueryState, Registry, Schedule, Stage, SystemDesc, component,
};
pub use luna_platform::{Actions, Input, InputEvent, KeyCode, MouseButton, Services, Time, Window};
pub use luna_platform_module::{PlatformFrame, PlatformHost, PlatformModule};
pub use {
    luna_agent_link, luna_app, luna_ecs, luna_i18n, luna_logic, luna_platform,
    luna_platform_module, luna_renderer, luna_resource, luna_scene, luna_script, luna_ui,
    luna_ui_kit, luna_video,
};

/// Runs one frame: hands `frame` to `luna.platform` (which publishes it in `First`), runs the
/// schedule and the invoke boundary. Returns false once something requested exit
/// (`luna_platform_module::request_exit`).
pub fn step(app: &mut App, frame: PlatformFrame) -> bool {
    luna_platform_module::hand(&app.registry, frame);
    app.update();
    !luna_platform_module::exit_requested(&app.registry)
}

struct Runner {
    app: App,
    host: Option<std::sync::Arc<PlatformHost>>,
}

impl luna_platform::PlatformApp for Runner {
    fn init(&mut self, platform: &mut luna_platform::Platform) {
        let window = platform.window().clone();
        let host = PlatformHost::new(Some(window), platform.services().clone());
        luna_platform_module::attach(&self.app.registry, &host);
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
