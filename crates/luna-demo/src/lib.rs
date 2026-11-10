//! The luna demo: a field of high-poly spheres on a ground slab (those on the diagonal
//! checker-textured) next to a pyramid of boxes that two thrown balls knock over, all driven by
//! `luna.physics`, lit by a sun and colored point lights and seen through a fly camera, with the
//! agent link open. The same project runs natively (`main.rs`) and in the browser (the wasm32
//! `start` entry in `web.rs`, which also links in the example modules listed there).
//!
//! The game is data: `assets/project.luna` lists its modules, its module directory (the example
//! counter script module in `assets/modules/counter`), its settings and its first scene,
//! `assets/scene.luna`, whose meshes and texture are imported assets. Behaviour is the `demo`
//! plugin: `demo.camera` flies the camera on the gameplay actions, `demo.bodies` draws physics
//! objects that come without a mesh.

mod bodies;
mod camera;
mod ui;
#[cfg(target_arch = "wasm32")]
mod web;

pub use bodies::{BodiesModule, Looks};
pub use camera::CameraModule;
pub use ui::{CLIP, DEMO_UI, DemoUi, FONT, PICTURE, UiPanelModule};

use luna::luna_platform;
use luna::luna_renderer::{RendererConfig, RendererModule};
use luna::luna_scene::SOURCE_BLOB;
use luna::luna_ui::UiVideo;
use luna::{AddLinked, App, ModuleError, Plugin, Project};
use serde_json::json;

/// The scene's assets by the path that names them, with their bytes and import descriptions:
/// a unit cube sphere with 196,608 triangles and the cube (-1, -1, -1)..(1, 1, 1), both cooked
/// by `build.rs`, the checker texture, the font the UI panel's rich text shows and the clip its
/// video player plays.
const ASSETS: [(&str, &[u8], &str); 5] = [
    (
        "sphere.lvgm",
        include_bytes!(concat!(env!("OUT_DIR"), "/sphere.lvgm")),
        include_str!("../assets/sphere.lvgm.luna"),
    ),
    (
        "cube.lvgm",
        include_bytes!(concat!(env!("OUT_DIR"), "/cube.lvgm")),
        include_str!("../assets/cube.lvgm.luna"),
    ),
    (
        PICTURE,
        include_bytes!("../assets/checker.png"),
        include_str!("../assets/checker.png.luna"),
    ),
    (
        FONT,
        include_bytes!("../assets/fonts/Inter_Regular.woff2"),
        include_str!("../assets/fonts/Inter_Regular.woff2.luna"),
    ),
    (
        CLIP,
        include_bytes!("../assets/video/clip.ogv"),
        include_str!("../assets/video/clip.ogv.luna"),
    ),
];

/// The `id=` of an import description's header.
fn description_id(text: &str) -> String {
    let doc = luna_format::parse(text).expect("an import description");
    let id = doc.sections[0].attrs.iter().find(|a| a.0 == "id");
    id.expect("a description with an id").1.to_text()
}

/// The demo's project file: its directory is the project root.
#[cfg(not(target_arch = "wasm32"))]
const PROJECT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/project.luna");

/// The files of the project the browser build carries, since the browser has none to read: the
/// main scene and the example counter script module.
#[cfg(target_arch = "wasm32")]
const FILES: [(&str, &str); 3] = [
    ("scene.luna", include_str!("../assets/scene.luna")),
    (
        "modules/counter/counter.luna",
        include_str!("../assets/modules/counter/counter.luna"),
    ),
    (
        "modules/counter/counter.ts",
        include_str!("../assets/modules/counter/counter.ts"),
    ),
];

/// The demo's project: natively its file, in the browser its text and [`FILES`].
pub fn project() -> Project {
    #[cfg(not(target_arch = "wasm32"))]
    return Project::open(PROJECT).unwrap_or_else(|e| panic!("the demo's project: {e}"));
    #[cfg(target_arch = "wasm32")]
    {
        let text = include_str!("../assets/project.luna");
        let tags = luna::luna_app::builtin_tags();
        let mut project = Project::from_text(text, &tags).expect("the demo's project");
        project.root = "assets".into();
        project.files = FILES.to_vec();
        project
    }
}

/// The App the demo's project builds, with `renderer`.
pub fn app(renderer: RendererConfig) -> App {
    app_of(&project(), renderer)
}

/// The App the project at `root` builds with the demo's modules and `renderer`.
pub fn app_in(renderer: RendererConfig, root: &str) -> App {
    let project = Project::open(std::path::Path::new(root).join("project.luna"));
    app_of(&project.unwrap_or_else(|e| panic!("{e}")), renderer)
}

fn app_of(project: &Project, renderer: RendererConfig) -> App {
    let renderer = move |app: &mut App| app.add_module(RendererModule::new(renderer));
    let linked: [(&str, AddLinked); 2] = [("demo", &add_demo), ("luna.renderer", &renderer)];
    project.app(&linked).unwrap_or_else(|e| panic!("{e}"))
}

/// The game's own modules: the `demo` plugin, which also imports the sources its binary
/// carries, so the main scene finds them.
fn add_demo(app: &mut App) -> Result<(), ModuleError> {
    let demo = Plugin::new("demo").with(CameraModule).with(BodiesModule);
    app.add_plugin(demo.with(UiPanelModule))?;
    import_sources(app).map_err(ModuleError::Failed)
}

/// Imports the sources the binary carries, through the capability an agent would use.
fn import_sources(app: &mut App) -> Result<(), String> {
    let blob = app
        .world
        .blob_id(SOURCE_BLOB)
        .ok_or("luna.assets is not loaded")?;
    for (path, bytes, description) in ASSETS {
        // The bytes go in as a blob: a JSON byte array of the sphere would be megabytes. The
        // id comes from the embedded description, since the browser has no project files.
        let source = app.world.spawn_empty();
        app.world.set_blob(source, blob, bytes.to_vec());
        let id = description_id(description);
        let args = json!({ "path": path, "source": source.to_bits(), "id": id });
        let imported = app.invoke("asset.import", args);
        app.world.despawn(source);
        imported.map_err(|e| format!("importing {path}: {e}"))?;
    }
    // The UI panel was built before the clip was imported.
    let clip = luna::luna_scene::find_path(&app.world, CLIP);
    let ui = app.world.find_singleton(DEMO_UI);
    let video = ui.and_then(|s| app.world.get::<DemoUi>(s)?.video);
    if let Some(v) = video.and_then(|v| app.world.get_mut::<UiVideo>(v)) {
        v.stream = clip;
    }
    Ok(())
}

/// Opens the window and runs the demo's project with the agent link, natively also with the
/// docs server unless the environment turns it off, on wasm32 with the web build's linked
/// modules. Natively it blocks until the window closes; on wasm32 it returns and the browser
/// drives the frames.
pub fn run() -> Result<(), String> {
    luna_platform::init_logging();
    let linked: [(&str, AddLinked); 1] = [("demo", &add_demo)];
    #[cfg(target_arch = "wasm32")]
    return project().run(&linked, &web::linked());
    #[cfg(not(target_arch = "wasm32"))]
    project().run(&linked, &[])
}
