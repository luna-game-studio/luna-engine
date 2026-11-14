//! After one run with every module, the examples' entity files check against the contract files
//! with only `luna.scene` and `luna.assets` loaded.

use std::path::Path;

use luna::App;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::{AssetsModule, Codecs, SceneModule, read_scene};

/// The examples that are entity files without composition; the rest are prefab instances,
/// variants, import descriptions and project files, which are checked by other means.
const EXAMPLES: [&str; 2] = ["demo.scene.toml", "modules/combat/damage_zone.scene.toml"];

fn check(app: &App, file: &str) -> Result<(), String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/design/assets-examples")
        .join(file);
    let text = std::fs::read_to_string(path).unwrap();
    let model = luna_data::toml::parse(&text).unwrap();
    read_scene(&app.registry, &model, &Codecs::new(), &|_| None)
        .map(|_| ())
        .map_err(|errors| {
            let lines: Vec<String> = errors.iter().map(|e| format!("{file}:{e}")).collect();
            lines.join("\n")
        })
}

#[test]
fn the_examples_check_with_only_scene_and_assets_loaded_after_a_run_with_every_module() {
    let mut every = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    every.add_module(luna::luna_logic::LogicModule).unwrap();
    every
        .add_module(luna_example_gameplay::CombatModule)
        .unwrap();
    drop(every);

    // Rooted where the demo's App writes its contract files.
    let mut offline = App::new();
    offline.add_module(SceneModule).unwrap();
    offline.add_module(AssetsModule::default()).unwrap();
    assert!(
        offline
            .registry
            .component_id_by_name("luna-physics-module::RigidBody")
            .is_none()
    );
    for file in EXAMPLES {
        check(&offline, file).unwrap();
    }
}
