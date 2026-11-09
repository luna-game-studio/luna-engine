//! What loading every module's structured docs costs: parsing all files and building the index,
//! which the first `docs.search` does. Gated in release builds:
//! `taskset -c 0-11 cargo test --release -p luna-demo --test docs_cost -- --nocapture`.

use std::time::Instant;

use luna::luna_app::DocFile;
use luna::luna_renderer::{RenderImportModule, RendererConfig, RendererModule};
use luna::luna_scene::{AssetsModule, SceneModule};
use luna::{AgentLink, App, Module, ModuleContext, ModuleError, ModuleManifest, PlatformModule};
use luna_physics_module::PhysicsModule;
use luna_physics_module::hair::PhysicsHairModule;
use serde_json::json;

/// Carries the doc files of every engine module without loading any of them.
struct AllDocs;

impl Module for AllDocs {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.all_docs", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        let modules: Vec<Box<dyn Module>> = vec![
            Box::new(PlatformModule),
            Box::new(SceneModule),
            Box::new(AssetsModule::default()),
            Box::new(RendererModule::new(RendererConfig::default())),
            Box::new(RenderImportModule),
            Box::new(PhysicsModule),
            Box::new(PhysicsHairModule),
            Box::new(luna::luna_ui::UiModule::default()),
            Box::new(luna::luna_logic::LogicModule),
            Box::new(AgentLink { port: 1 }),
            Box::new(luna_demo::SceneModule),
        ];
        modules.iter().flat_map(|m| m.docs()).collect()
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[test]
fn loading_every_module_s_docs_stays_within_budget() {
    // The cheapest of a few runs, each on a fresh App: the docs are parsed on first use.
    let mut best = f64::MAX;
    let mut entries = 0;
    for _ in 0..5 {
        let start = Instant::now();
        let mut app = App::new();
        app.add_module(AllDocs).unwrap();
        let found = app
            .invoke("docs.search", json!({ "query": "entity" }))
            .unwrap();
        best = best.min(start.elapsed().as_secs_f64() * 1e3);
        entries = found["total"].as_u64().unwrap();
    }
    println!(
        "docs: App with every module's docs and its first search in {best:.2} ms ({entries} hits for `entity`)"
    );
    if !cfg!(debug_assertions) {
        assert!(best <= 5.0, "loading docs took {best:.2} ms, over 5 ms");
    }
}
