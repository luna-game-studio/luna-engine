//! The luna demo: a field of high-poly spheres on a ground slab (those on the diagonal
//! checker-textured) next to a pyramid of boxes that two thrown balls knock over, all driven by
//! `luna.physics`, lit by a sun and colored point lights and seen through a fly camera, with the
//! agent link open. The same App runs natively (`main.rs`) and in the browser (the wasm32 `start`
//! entry in `web.rs`, which also links in the example modules listed there).
//!
//! The scene is data: `assets/scene.luna`, loaded with `scene.load`, whose meshes and texture are
//! assets imported with `asset.import`. Behaviour is the `demo` plugin: `demo.camera` flies the
//! camera on the gameplay actions, `demo.bodies` draws physics objects that come without a mesh.

mod bodies;
mod camera;
mod ui;
#[cfg(target_arch = "wasm32")]
mod web;

pub use bodies::{BodiesModule, Looks};
pub use camera::CameraModule;
pub use ui::{CLIP, DEMO_UI, DemoUi, FONT, PICTURE, UiPanelModule};

use luna::luna_platform;
use luna::luna_renderer::{RenderImportModule, RendererConfig, RendererModule};
use luna::luna_scene::{AssetsModule, SOURCE_BLOB};
use luna::luna_ui::{UiImportModule, UiModule, UiVideo};
use luna::{AgentLink, App, PlatformModule, Plugin};
use luna_physics_module::PhysicsModule;
use luna_physics_module::hair::PhysicsHairModule;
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
/// The scene, its meshes and texture referenced by asset id.
const SCENE: &str = include_str!("../assets/scene.luna");

/// The demo App: the engine modules, the `demo` plugin and the scene, with the project root
/// `assets`.
pub fn app(renderer: RendererConfig) -> App {
    app_in(renderer, "assets")
}

/// The demo App over the project at `root`.
pub fn app_in(renderer: RendererConfig, root: &str) -> App {
    let mut app = App::new();
    // `luna.assets` first, so the modules after it register their data kinds with it.
    app.add_module(luna::luna_scene::SceneModule)
        .expect("luna.scene module");
    app.add_module(AssetsModule::new(root))
        .expect("luna.assets module");
    app.add_module(PlatformModule).expect("platform module");
    app.add_module(RendererModule::new(renderer))
        .expect("renderer module");
    app.add_module(RenderImportModule)
        .expect("render import module");
    app.add_module(PhysicsModule::default())
        .expect("physics module");
    app.add_module(PhysicsHairModule::default())
        .expect("physics hair module");
    app.add_module(UiModule::default()).expect("luna.ui module");
    app.add_module(UiImportModule)
        .expect("luna.ui_import module");
    app.add_module(luna::luna_video::VideoModule)
        .expect("luna.video module");
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    let demo = Plugin::new("demo").with(CameraModule).with(BodiesModule);
    app.add_plugin(demo.with(UiPanelModule))
        .expect("demo plugin");
    load_scene(&mut app);
    app
}

/// Imports the assets and loads the scene, through the capabilities an agent would use.
fn load_scene(app: &mut App) {
    let blob = app
        .world
        .blob_id(SOURCE_BLOB)
        .expect("luna.assets is loaded");
    for (path, bytes, description) in ASSETS {
        // The bytes go in as a blob: a JSON byte array of the sphere would be megabytes. The
        // id comes from the embedded description, since the browser has no project files.
        let source = app.world.spawn_empty();
        app.world.set_blob(source, blob, bytes.to_vec());
        let id = description_id(description);
        let args = json!({ "path": path, "source": source.to_bits(), "id": id });
        let imported = app.invoke("asset.import", args);
        app.world.despawn(source);
        imported.unwrap_or_else(|e| panic!("importing {path}: {e}"));
    }
    app.invoke("scene.load", json!({ "scene": SCENE }))
        .unwrap_or_else(|e| panic!("loading the scene: {e}"));
    // The UI panel was built before the clip was imported.
    let clip = luna::luna_scene::find_path(&app.world, CLIP);
    let ui = app.world.find_singleton(DEMO_UI);
    let video = ui.and_then(|s| app.world.get::<DemoUi>(s)?.video);
    if let Some(v) = video.and_then(|v| app.world.get_mut::<UiVideo>(v)) {
        v.stream = clip;
    }
}

/// Opens the window and runs the demo with the agent link, natively also with the docs server
/// unless the environment turns it off, on wasm32 with the web build's linked modules. Natively
/// it blocks until the window closes; on wasm32 it returns and the browser drives the frames.
pub fn run() -> Result<(), luna_platform::PlatformError> {
    luna_platform::init_logging();
    let mut app = app(RendererConfig::default());
    app.add_module(agent_link()).expect("agent link module");
    load_example_script(&mut app);
    // Agents drive the demo, so they may run code in it.
    let host = app.world.find_singleton(luna::luna_script::MODULE);
    let settings = host.and_then(|e| app.world.get_mut::<luna::luna_script::ScriptSettings>(e));
    settings.expect("luna.script is loaded").eval = 1;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(docs) = luna_docs_http::DocsHttp::from_env() {
        app.add_module(docs).expect("docs server module");
    }
    #[cfg(target_arch = "wasm32")]
    return luna::run_web(app, &web::linked());
    #[cfg(not(target_arch = "wasm32"))]
    luna::run(app)
}

/// Adds the example counter script module from its text, which works the same in the browser,
/// where there are no files to read.
fn load_example_script(app: &mut App) {
    let manifest = include_str!("../../luna-script/examples/counter/counter.luna");
    let ts = include_str!("../../luna-script/examples/counter/counter.ts");
    luna::luna_script::load_files(app, manifest, "counter.ts", [("counter.ts", ts)])
        .expect("the example counter script module");
}

/// Natively the port comes from `LUNA_MCP_PORT`; in the browser from the page's `?luna_mcp=`.
fn agent_link() -> AgentLink {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(port) = std::env::var("LUNA_MCP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        return AgentLink { port };
    }
    AgentLink::default()
}
