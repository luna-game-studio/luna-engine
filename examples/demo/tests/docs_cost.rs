//! What loading every module's structured docs costs: parsing all files and building the index,
//! which the first `docs.search` does, with the translation tables there are and with a
//! synthetic Chinese translation of every entry. Gated in release builds:
//! `taskset -c 0-11 cargo test --release -p luna-demo --test docs_cost -- --nocapture`.

use std::collections::BTreeMap;
use std::time::Instant;

use luna::luna_app::DocFile;
use luna::luna_app::testing::translatable;
use luna::luna_ecs::{ChannelDesc, ChannelId, ComponentDesc};
use luna::luna_renderer::{Backend, RenderImportModule, RendererConfig, RendererModule, Target};
use luna::luna_scene::{AssetsModule, SceneModule};
use luna::{
    AgentLink, App, CapabilityDesc, Module, ModuleContext, ModuleError, ModuleManifest,
    PlatformModule,
};
use luna_physics_module::PhysicsModule;
use luna_physics_module::hair::PhysicsHairModule;
use serde_json::{Value, json};

/// Carries the doc files of every engine module without loading any of them, and registers what
/// their files are joined with and their entries are generated from: the components, channels
/// and API tables the modules declare, and their capabilities. With `tables`, those replace the
/// modules' translation tables.
#[derive(Clone)]
struct AllDocs {
    components: Vec<ComponentDesc>,
    channels: Vec<ChannelDesc>,
    apis: Vec<serde_json::Value>,
    capabilities: Vec<CapabilityDesc>,
    tables: Option<Vec<DocFile>>,
}

/// What the demo's modules and luna.logic declare: what `AllDocs` registers.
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
    let names: Vec<String> = app.modules().into_iter().map(|m| m.manifest.name).collect();
    let apis = names
        .iter()
        .flat_map(|n| app.exports(n).map(|e| e.apis).unwrap_or_default());
    let apis = apis.collect();
    let caps = app
        .capabilities()
        .iter()
        .filter(|(m, _)| *m != luna::luna_app::CORE);
    let capabilities = caps.map(|(_, d)| d.clone()).collect();
    let r = &app.registry;
    let components = r.components().map(|(_, d)| d.clone()).collect();
    let channels = (0..).map_while(|i| r.channel_desc(ChannelId(i)));
    AllDocs {
        components,
        channels: channels.cloned().collect(),
        apis,
        capabilities,
        tables: None,
    }
}

impl Module for AllDocs {
    fn manifest(&self) -> ModuleManifest {
        let tables = self.apis.iter().map(|d| {
            let name = d["api"]["name"].as_str().unwrap_or_default();
            (
                name.to_string(),
                d["api"]["minor"].as_u64().unwrap_or(0) as u32,
            )
        });
        let manifest = ModuleManifest::new("test.all_docs", "0.1.0");
        tables.fold(manifest, |m, (name, minor)| m.provides_api(name, minor))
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
        let files = modules.iter().flat_map(|m| m.docs());
        match &self.tables {
            None => files.collect(),
            Some(tables) => (files.filter(|f| !f.0.ends_with(".docs.toml")))
                .chain(tables.iter().copied())
                .collect(),
        }
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        for d in &self.components {
            registry.register_dynamic(d.clone())?;
        }
        for c in &self.channels {
            registry.register_channel(c.clone())?;
        }
        for d in &self.apis {
            ctx.provide_api(&d.to_string(), |_| 0)?;
        }
        for d in &self.capabilities {
            ctx.capability(d.clone(), |_, _| Ok(json!({})))?;
        }
        Ok(())
    }
}

/// `en` with every letter outside code and link targets replaced by a CJK character: Chinese of
/// the English's length whose code spans and links are the English's, an English word always
/// the same Chinese one, so terms recur as a translation's do.
fn zh(en: &str) -> String {
    let (mut code, mut target, mut prev, mut at) = (false, false, ' ', 0);
    let chars = en.chars().map(|c| {
        match c {
            '`' => code = !code,
            '(' if prev == ']' && !code => target = true,
            ')' if target => target = false,
            _ => {}
        }
        prev = c;
        at = if c.is_alphabetic() { at + 1 } else { 0 };
        match code || target || !c.is_alphabetic() {
            true => c,
            false => char::from_u32(0x4e00 + (c as u32 * 31 + at * 7) % 3000).unwrap(),
        }
    });
    chars.collect()
}

/// `english` with each of its texts in `zh`, as TOML keys under `prefix`; `source` as it is.
fn toml_keys(prefix: &str, english: &Value, out: &mut String) {
    for (key, v) in english.as_object().unwrap() {
        let key = format!("{prefix}{}", json!(key));
        let text = |s: &Value| json!(zh(s.as_str().unwrap()));
        match v {
            Value::Object(_) => toml_keys(&format!("{key}."), v, out),
            Value::Array(list) => {
                let list: Vec<Value> = list.iter().map(text).collect();
                out.push_str(&format!("{key} = {}\n", json!(list)));
            }
            _ if key == "\"source\"" => out.push_str(&format!("{key} = {v}\n")),
            _ => out.push_str(&format!("{key} = {}\n", text(v))),
        }
    }
}

/// A fresh Chinese translation of every entry of `all` a table can translate, each text of the
/// English's length, in a `zh-CN.docs.toml` table per docs directory; and how many there are.
fn synthetic_tables(all: &AllDocs) -> (Vec<DocFile>, usize) {
    let mut app = App::new();
    app.add_module(all.clone()).unwrap();
    let listed = translatable(&mut app, "test.all_docs");
    let mut tables: BTreeMap<String, String> = BTreeMap::new();
    for (dir, id, english) in &listed {
        let table = tables.entry(format!("{dir}/zh-CN.docs.toml")).or_default();
        table.push_str(&format!("[{}]\n", json!(id)));
        toml_keys("", english, table);
    }
    let files = tables
        .into_iter()
        .map(|(path, text)| -> DocFile { (path.leak(), text.leak()) });
    (files.collect(), listed.len())
}

/// The cheapest of a few first searches, each on a fresh App with `all`: the docs are parsed on
/// first use, so an App starts without parsing them and its first search pays for parsing and
/// indexing. Also the cheapest App, the hits for `entity` and the entries served in Chinese.
fn first_search(all: &AllDocs) -> (f64, f64, u64, usize) {
    let (mut app_ms, mut best) = (f64::MAX, f64::MAX);
    let (mut entries, mut chinese) = (0, 0);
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
        let listed = app.invoke(
            "docs.search",
            json!({ "query": "", "module": "test.all_docs", "lang": "zh-CN" }),
        );
        let hits = listed.unwrap()["hits"].as_array().unwrap().clone();
        chinese = hits.iter().filter(|h| h["lang"] == "zh-CN").count();
    }
    (app_ms, best, entries, chinese)
}

#[test]
fn loading_every_module_s_docs_stays_within_budget() {
    let all = all_docs();
    let (app_ms, best, entries, chinese) = first_search(&all);
    let (tables, made) = synthetic_tables(&all);
    let full = AllDocs {
        tables: Some(tables),
        ..all.clone()
    };
    let (_, full_best, _, served) = first_search(&full);
    assert_eq!(served, made, "every synthetic translation is served");
    let mut parse_ms = f64::MAX;
    for _ in 0..20 {
        let start = Instant::now();
        for (path, text) in all.docs() {
            if path.ends_with(".md") {
                luna::luna_app::parse_operation(text).unwrap();
            } else {
                luna_data::toml::parse(text).unwrap();
            }
        }
        parse_ms = parse_ms.min(start.elapsed().as_secs_f64() * 1e3);
    }
    // shortcut: the core's files are left out and every Markdown file is read as an operation,
    // without the reference reader's sections; parse them as the store does if this line is
    // ever gated.
    println!(
        "docs: reading the engine modules' doc files but the core's alone, each Markdown file as \
         an operation, takes {parse_ms:.2} ms"
    );
    println!(
        "docs: App with every module's docs in {app_ms:.2} ms, its first search in {best:.2} ms \
         ({entries} hits for `entity`, {chinese} entries served in Chinese)"
    );
    println!(
        "docs: with a Chinese translation of each of its {made} translatable entries, the first \
         search takes {full_best:.2} ms"
    );
    if !cfg!(debug_assertions) {
        // On the machine the tests run on (an i5-14490F, beside other builds at a load average
        // of 13 to 16) about 4 ms with the tables there are and 7 ms with every entry translated;
        // over 10 ms is a regression.
        for (what, ms) in [("", best), (" with every entry translated", full_best)] {
            assert!(
                ms <= 10.0,
                "the first docs search{what} took {ms:.2} ms, over 10 ms"
            );
        }
    }
}
