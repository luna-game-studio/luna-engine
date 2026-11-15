//! What loading every module's structured docs costs: parsing all files and building the index,
//! which the first `docs.search` does. Gated in release builds:
//! `taskset -c 0-11 cargo test --release -p luna-demo --test docs_cost -- --nocapture`.

use std::time::Instant;

use luna::luna_app::DocFile;
use luna::luna_ecs::{ChannelDesc, ChannelId, ComponentDesc};
use luna::luna_renderer::{Backend, RenderImportModule, RendererConfig, RendererModule, Target};
use luna::luna_scene::{AssetsModule, SceneModule};
use luna::{AgentLink, App, Module, ModuleContext, ModuleError, ModuleManifest, PlatformModule};
use luna_physics_module::PhysicsModule;
use luna_physics_module::hair::PhysicsHairModule;
use serde_json::json;

/// Carries the doc files of every engine module without loading any of them, and registers the
/// components and channels they register, which their component and channel files are joined
/// with.
#[derive(Clone)]
struct AllDocs(Vec<ComponentDesc>, Vec<ChannelDesc>);

/// What the demo's modules and luna.logic register: the descriptors `AllDocs` registers.
fn all_docs() -> AllDocs {
    let mut app = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    app.add_module(luna::luna_logic::LogicModule).unwrap();
    let r = &app.registry;
    let components = r.components().map(|(_, d)| d.clone()).collect();
    let channels = (0..).map_while(|i| r.channel_desc(ChannelId(i)));
    AllDocs(components, channels.cloned().collect())
}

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
            Box::new(PhysicsModule::default()),
            Box::new(PhysicsHairModule::default()),
            Box::new(luna::luna_ui::UiModule::default()),
            Box::new(luna::luna_logic::LogicModule),
            Box::new(AgentLink { port: 1 }),
            Box::new(luna_demo::CameraModule),
            Box::new(luna_demo::BodiesModule),
            Box::new(luna_demo::UiPanelModule),
        ];
        modules.iter().flat_map(|m| m.docs()).collect()
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        for d in &self.0 {
            registry.register_dynamic(d.clone())?;
        }
        for c in &self.1 {
            registry.register_channel(c.clone())?;
        }
        Ok(())
    }
}

#[test]
fn loading_every_module_s_docs_stays_within_budget() {
    // The cheapest of a few runs, each on a fresh App: the docs are parsed on first use, so an
    // App starts without parsing them and its first search pays for parsing and indexing.
    let (mut app_ms, mut best) = (f64::MAX, f64::MAX);
    let mut entries = 0;
    let all = all_docs();
    for _ in 0..20 {
        let start = Instant::now();
        let mut app = App::new();
        app.add_module(all.clone()).unwrap();
        let built = Instant::now();
        let found = app
            .invoke("docs.search", json!({ "query": "entity" }))
            .unwrap();
        app_ms = app_ms.min((built - start).as_secs_f64() * 1e3);
        best = best.min(built.elapsed().as_secs_f64() * 1e3);
        entries = found["total"].as_u64().unwrap();
    }
    let mut parse_ms = f64::MAX;
    for _ in 0..20 {
        let start = Instant::now();
        for (path, text) in all.docs() {
            if path.ends_with(".md") {
                luna::luna_app::parse_operation(text).unwrap();
            } else if path.ends_with(".docs.toml") {
                luna_data::toml::parse(text).unwrap();
            } else {
                luna::luna_app::parse_doc_file(text).unwrap();
            }
        }
        parse_ms = parse_ms.min(start.elapsed().as_secs_f64() * 1e3);
    }
    println!("docs: parsing the modules' doc files alone takes {parse_ms:.2} ms");
    println!(
        "docs: App with every module's docs in {app_ms:.2} ms, its first search in {best:.2} ms ({entries} hits for `entity`)"
    );
    if !cfg!(debug_assertions) {
        // About 5 ms on the machine the tests run on (an i5-14490F); twice that is a regression.
        assert!(
            best <= 10.0,
            "the first docs search took {best:.2} ms, over 10 ms"
        );
    }
}
