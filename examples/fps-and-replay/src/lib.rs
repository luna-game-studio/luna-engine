//! FPS and Replay and the engine integration fixtures.

mod bodies;
mod camera;
mod relay;
pub use relay::{Combatant, RelayRules, RelayStatus};
mod ui;
#[cfg(target_arch = "wasm32")]
mod web;

pub use bodies::{BodiesModule, Looks};
pub use camera::CameraModule;
pub use ui::{CLIP, DEMO_UI, DemoUi, FONT, PICTURE, UiPanelModule};

use luna::luna_platform;
#[cfg(not(target_arch = "wasm32"))]
use luna::luna_renderer::{RendererConfig, RendererModule};
#[cfg(not(target_arch = "wasm32"))]
use luna::luna_scene::SOURCE_BLOB;
use luna::luna_video::UiVideo;
use luna::{AddLinked, App, ModuleError, Plugin, Project};
#[cfg(not(target_arch = "wasm32"))]
use serde_json::json;

/// Natively, the scene's assets by the path that names them, with their bytes and import
/// descriptions: a unit cube sphere with 196,608 triangles and the cube (-1, -1, -1)..(1, 1, 1),
/// both cooked by `build.rs`, the checker texture, the font the UI panel's rich text shows and
/// the clip its video player plays.
#[cfg(not(target_arch = "wasm32"))]
const ASSETS: [(&str, &[u8], &str); 5] = [
    (
        "sphere.lvgm",
        include_bytes!(concat!(env!("OUT_DIR"), "/sphere.lvgm")),
        include_str!("../assets/sphere.lvgm.import"),
    ),
    (
        "cube.lvgm",
        include_bytes!(concat!(env!("OUT_DIR"), "/cube.lvgm")),
        include_str!("../assets/cube.lvgm.import"),
    ),
    (
        PICTURE,
        include_bytes!("../assets/checker.png"),
        include_str!("../assets/checker.png.import"),
    ),
    (
        FONT,
        include_bytes!("../assets/fonts/Inter_Regular.woff2"),
        include_str!("../assets/fonts/Inter_Regular.woff2.import"),
    ),
    (
        CLIP,
        include_bytes!("../assets/video/clip.ogv"),
        include_str!("../assets/video/clip.ogv.import"),
    ),
];

/// The `id` of an import description's kind table.
#[cfg(not(target_arch = "wasm32"))]
fn description_id(text: &str) -> String {
    let file = luna_data::toml::parse(text).expect("an import description");
    let id = file
        .as_table()
        .and_then(|t| t.get("import")?.as_table()?.get("id")?.as_str());
    id.expect("a description with an id").to_string()
}

/// The project's file in the assets directory.
#[cfg(not(target_arch = "wasm32"))]
pub const PROJECT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/luna.project");

#[cfg(not(target_arch = "wasm32"))]
pub fn relay_app(renderer: RendererConfig) -> Result<App, String> {
    let renderer = move |app: &mut App| app.add_module(RendererModule::new(renderer));
    let linked: [(&str, AddLinked); 2] = [("relay", &relay::add), ("luna.renderer", &renderer)];
    Project::open(PROJECT)?.app(&linked)
}

#[cfg(not(target_arch = "wasm32"))]
fn fixture_project(path: &std::path::Path) -> Result<Project, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut tags = luna::luna_app::builtin_tags();
    tags.push("fixture");
    let mut project = Project::from_text(&source, &tags)?;
    project.root = path.parent().ok_or("no project root")?.into();
    Ok(project)
}

/// The integration tests' project with the gallery scene.
#[cfg(not(target_arch = "wasm32"))]
pub fn project() -> Project {
    fixture_project(std::path::Path::new(PROJECT))
        .unwrap_or_else(|e| panic!("the fixture project: {e}"))
}

/// The App the demo's project builds, with `renderer`.
#[cfg(not(target_arch = "wasm32"))]
pub fn app(renderer: RendererConfig) -> App {
    app_of(&project(), renderer)
}

/// The App the project at `root` builds with the demo's modules and `renderer`.
#[cfg(not(target_arch = "wasm32"))]
pub fn app_in(renderer: RendererConfig, root: &str) -> App {
    let project = fixture_project(&std::path::Path::new(root).join("luna.project"));
    app_of(&project.unwrap_or_else(|e| panic!("{e}")), renderer)
}

#[cfg(not(target_arch = "wasm32"))]
fn app_of(project: &Project, renderer: RendererConfig) -> App {
    let renderer = move |app: &mut App| app.add_module(RendererModule::new(renderer));
    let linked: [(&str, AddLinked); 2] = [("demo", &add_demo), ("luna.renderer", &renderer)];
    project.app(&linked).unwrap_or_else(|e| panic!("{e}"))
}

/// The game's own modules: the `demo` plugin, which natively also imports the sources its
/// binary carries, so the main scene finds them; in the browser they come from the pack.
fn add_demo(app: &mut App) -> Result<(), ModuleError> {
    let kit = luna::luna_ui_kit::UI_KIT;
    if app.module(kit).is_some() {
        app.enable_module(kit)?;
    } else {
        app.add_module(luna::luna_ui_kit::UiKitModule)?;
    }
    let demo = Plugin::new("demo").with(CameraModule).with(BodiesModule);
    app.add_plugin(demo.with(UiPanelModule))?;
    #[cfg(not(target_arch = "wasm32"))]
    import_sources(app).map_err(ModuleError::Failed)?;
    // The UI panel's rich text and video player name these by path; in the browser they load
    // from the pack here. The panel was built before them.
    for path in [PICTURE, FONT] {
        if let Err(e) = luna::luna_scene::load_path(&mut app.registry, path) {
            return Err(ModuleError::Failed(format!("loading {path}: {e}")));
        }
    }
    let clip = luna::luna_scene::load_path(&mut app.registry, CLIP).ok();
    let ui = app.registry.find_singleton(DEMO_UI);
    let video = ui.and_then(|s| app.registry.get::<DemoUi>(s)?.video);
    if let Some(v) = video.and_then(|v| app.registry.get_mut::<UiVideo>(v)) {
        v.stream = clip;
    }
    Ok(())
}

/// Imports the sources the binary carries, through the capability an agent would use.
#[cfg(not(target_arch = "wasm32"))]
fn import_sources(app: &mut App) -> Result<(), String> {
    let blob = app
        .registry
        .blob_id(SOURCE_BLOB)
        .ok_or("luna.assets is not loaded")?;
    for (path, bytes, description) in ASSETS {
        // The bytes go in as a blob: a JSON byte array of the sphere would be megabytes. The
        // id comes from the embedded description, since the browser has no project files.
        let source = app.registry.spawn_empty();
        app.registry.set_blob(source, blob, bytes.to_vec());
        let id = description_id(description);
        let args = json!({ "path": path, "source": source.to_bits(), "id": id });
        let imported = app.invoke("asset.import", args);
        app.registry.despawn(source);
        imported.map_err(|e| format!("importing {path}: {e}"))?;
    }
    Ok(())
}

/// Opens the window and runs the demo's project with the agent link, natively also with the
/// docs server unless the environment turns it off. It blocks until the window closes.
#[cfg(not(target_arch = "wasm32"))]
pub fn run() -> Result<(), String> {
    run_with("relay", &relay::add)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_fixture() -> Result<(), String> {
    luna_platform::init_logging();
    fixture_project(std::path::Path::new(PROJECT))?.run(&[("demo", &add_demo)], &[])
}

/// Runs the native demo with the selection panel over the game window.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_editor() -> Result<(), String> {
    run_with("relay", &|app| {
        relay::add(app)?;
        luna::luna_script::load(
            app,
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/luna-editor/luna.module"
            ),
        )
        .map(drop)
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn run_with(module: &str, add: AddLinked<'_>) -> Result<(), String> {
    luna_platform::init_logging();
    Project::open(PROJECT)?.run(&[(module, add)], &[])
}

/// Runs the demo's web pack `pack` (`packages/web.package` cooked) with the web build's linked
/// modules; it returns and the browser drives the frames.
#[cfg(target_arch = "wasm32")]
pub fn run_pack(pack: Vec<u8>) -> Result<(), String> {
    luna_platform::init_logging();
    let linked: [(&str, AddLinked); 2] = [("relay", &relay::add), ("demo", &add_demo)];
    Project::from_pack(pack)?.run(&linked, &web::linked())
}

/// The asset tool (`fps-and-replay asset <command>`, the commands of `luna-asset`) over the demo's
/// project with the demo's own modules.
#[cfg(not(target_arch = "wasm32"))]
pub fn asset_tool(args: &[String]) -> std::process::ExitCode {
    let add = |app: &mut App| {
        if args.windows(2).any(|pair| pair == ["pack", "web"]) {
            import_sources(app).map_err(ModuleError::Failed)?;
        }
        relay::add(app)
    };
    let linked: [(&str, AddLinked); 2] = [("relay", &add), ("demo", &add_demo)];
    luna::asset_tool(args, std::path::Path::new(PROJECT), &linked)
}

/// The module tool (`fps-and-replay module <command>`, the commands of `luna-module`) over the
/// demo's project with the demo's own modules: `module build --web --release` writes the crate
/// its web build links its compiled modules from.
#[cfg(not(target_arch = "wasm32"))]
pub fn module_tool(args: &[String]) -> std::process::ExitCode {
    let linked: [(&str, AddLinked); 1] = [("relay", &relay::add)];
    luna::module_tool(args, std::path::Path::new(PROJECT), &linked)
}
