//! What loading every module's structured docs costs: parsing all files and building the index,
//! which the first `docs.search` does, with the translation tables there are and with a
//! synthetic Chinese translation of every entry. Gated in release builds:
//! `taskset -c 0-11 cargo test --release -p luna-demo --test docs_cost -- --nocapture`.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use luna::luna_app::DocFile;
use luna::luna_app::testing::translatable;
use luna::luna_ecs::{ChannelDesc, ChannelId, ComponentDesc};
use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::{App, CapabilityDesc, Module, ModuleContext, ModuleError, ModuleManifest};
use serde_json::{Value, json};

/// One module of the demo's App as the docs see it, without loading the module: its name and
/// docs directory, its doc files, and what its files are joined with and its entries generated
/// from (its components, channels and API tables, its capabilities and its singletons). Each is
/// registered under its own name, so its capabilities' and singletons' translations are read
/// from its own docs directory's table, as the engine reads them. With `tables`, those replace
/// its translation tables.
#[derive(Clone)]
struct Stand {
    name: String,
    docs_dir: Option<String>,
    files: Vec<DocFile>,
    components: Vec<ComponentDesc>,
    channels: Vec<ChannelDesc>,
    apis: Vec<Value>,
    capabilities: Vec<CapabilityDesc>,
    singletons: Vec<String>,
    tables: Option<Vec<DocFile>>,
}

/// Every module of the demo's App and luna.logic but the core, each as a `Stand`.
type AllDocs = Vec<Stand>;

/// The files of docs directory `dir` and of its subdirectories but those in `others` (other
/// modules' docs directories), read from disk and named as the store names them: `dir` joined
/// with the path below it.
fn doc_files(dir: &str, others: &[&str]) -> Vec<DocFile> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_string()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&d)) else {
            continue;
        };
        for e in entries.flatten() {
            let path = format!("{d}/{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                if !others.contains(&path.as_str()) {
                    dirs.push(path);
                }
                continue;
            }
            let text = std::fs::read_to_string(e.path()).unwrap();
            files.push((&*path.leak(), &*text.leak()));
        }
    }
    files.sort();
    files
}

/// What the demo's modules and luna.logic declare, module by module.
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
    // The singletons each module made, as the docs attribute them.
    let mut singletons: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let listed = app.invoke("docs.search", json!({ "query": "", "kind": "singleton" }));
    for h in listed.unwrap()["hits"].as_array().unwrap() {
        let (module, id) = (h["module"].as_str().unwrap(), h["id"].as_str().unwrap());
        singletons.entry(module.into()).or_default().push(id.into());
    }
    let r = &app.registry;
    let channels: Vec<&ChannelDesc> = (0..).map_while(|i| r.channel_desc(ChannelId(i))).collect();
    let infos = app.modules().into_iter();
    let infos: Vec<_> = infos
        .filter(|m| m.manifest.name != luna::luna_app::CORE)
        .collect();
    let dirs: Vec<&str> = infos
        .iter()
        .filter_map(|m| m.manifest.docs.as_deref())
        .collect();
    let files: BTreeMap<String, Vec<DocFile>> = (infos.iter())
        .filter_map(|m| Some((m.manifest.name.clone(), m.manifest.docs.as_deref()?)))
        .map(|(name, dir)| (name, doc_files(dir, &dirs)))
        .collect();
    let stands = infos.into_iter().map(|m| {
        let name = m.manifest.name;
        let exports = app.exports(&name).unwrap();
        let owned = exports.owned;
        let components = (owned.components.iter())
            .filter_map(|c| r.component_desc(r.component_id_by_name(c)?).cloned());
        let channels = (channels.iter()).filter(|c| owned.channels.contains(&c.record.name));
        let capabilities = (app.capabilities().iter())
            .filter(|(owner, _)| **owner == name)
            .map(|(_, d)| d.clone());
        Stand {
            docs_dir: m.manifest.docs,
            files: files.get(&name).cloned().unwrap_or_default(),
            components: components.collect(),
            channels: channels.map(|c| (*c).clone()).collect(),
            apis: exports.apis,
            capabilities: capabilities.collect(),
            singletons: singletons.get(&name).cloned().unwrap_or_default(),
            tables: None,
            name,
        }
    });
    stands.collect()
}

impl Module for Stand {
    fn manifest(&self) -> ModuleManifest {
        let tables = self.apis.iter().map(|d| {
            let name = d["api"]["name"].as_str().unwrap_or_default();
            (
                name.to_string(),
                d["api"]["minor"].as_u64().unwrap_or(0) as u32,
            )
        });
        let mut manifest = ModuleManifest::new(&self.name, "0.1.0");
        if let Some(dir) = &self.docs_dir {
            manifest = manifest.docs_dir(dir);
        }
        tables.fold(manifest, |m, (name, minor)| m.provides_api(name, minor))
    }
    fn docs(&self) -> Vec<DocFile> {
        match &self.tables {
            None => self.files.clone(),
            Some(tables) => (self.files.iter())
                .filter(|f| !f.0.ends_with(".docs.toml"))
                .chain(tables)
                .copied()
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
            ctx.provide(
                luna::luna_app::ApiDesc::parse(&d.to_string()).map_err(ModuleError::Failed)?,
                |_| 0,
            )?;
        }
        for d in &self.capabilities {
            ctx.capability(d.clone(), |_, _| Ok(json!({})))?;
        }
        for s in &self.singletons {
            ctx.registry().singleton(s);
        }
        Ok(())
    }
}

/// An App with every stand of `all`.
fn app_with(all: &AllDocs) -> App {
    let mut app = App::new();
    for s in all {
        app.add_module(s.clone()).unwrap();
    }
    app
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

/// `all` with a fresh Chinese translation of every entry a table can translate in place of its
/// tables, each text of the English's length, in a `zh-CN.docs.toml` table per docs directory;
/// and how many there are.
fn synthetic_tables(all: &AllDocs) -> (AllDocs, usize) {
    let mut app = app_with(all);
    let mut made = 0;
    let stands = all.iter().map(|stand| {
        let listed = translatable(&mut app, &stand.name);
        made += listed.len();
        let mut tables: BTreeMap<String, String> = BTreeMap::new();
        for (dir, id, english) in &listed {
            let table = tables.entry(format!("{dir}/zh-CN.docs.toml")).or_default();
            table.push_str(&format!("[{}]\n", json!(id)));
            toml_keys("", english, table);
        }
        let files = tables
            .into_iter()
            .map(|(path, text)| -> DocFile { (path.leak(), text.leak()) });
        Stand {
            tables: Some(files.collect()),
            ..stand.clone()
        }
    });
    let stands = stands.collect();
    (stands, made)
}

/// How many entries the translation tables of `all` hold.
fn table_entries(all: &AllDocs) -> usize {
    let files = all.iter().flat_map(|s| s.docs());
    let tables = files.filter(|f| f.0.ends_with(".docs.toml"));
    let parsed = tables.map(|(path, text)| {
        let table = luna_data::toml::parse(text).unwrap_or_else(|e| panic!("{path}: {e:?}"));
        table.as_table().map_or(0, |t| t.len())
    });
    parsed.sum()
}

/// The cheapest of a few first searches, each on a fresh App with `all`: the docs are parsed on
/// first use, so an App starts without parsing them and its first search pays for parsing and
/// indexing. Also the cheapest App, the hits for `entity` and the entries of `all`'s modules
/// served in Chinese.
fn first_search(all: &AllDocs) -> (f64, f64, u64, usize) {
    let (mut app_ms, mut best) = (f64::MAX, f64::MAX);
    let (mut entries, mut chinese) = (0, 0);
    for _ in 0..20 {
        let start = Instant::now();
        let mut app = app_with(all);
        let built = Instant::now();
        let found = app
            .invoke("docs.search", json!({ "query": "entity" }))
            .unwrap();
        app_ms = app_ms.min((built - start).as_secs_f64() * 1e3);
        best = best.min(built.elapsed().as_secs_f64() * 1e3);
        entries = found["total"].as_u64().unwrap();
        chinese = 0;
        for s in all {
            let listed = app.invoke(
                "docs.search",
                json!({ "query": "", "module": s.name, "lang": "zh-CN" }),
            );
            let hits = listed.unwrap()["hits"].as_array().unwrap().clone();
            chinese += hits.iter().filter(|h| h["lang"] == "zh-CN").count();
        }
    }
    (app_ms, best, entries, chinese)
}

#[test]
fn loading_every_module_s_docs_stays_within_budget() {
    let all = all_docs();
    let (app_ms, best, entries, chinese) = first_search(&all);
    assert_eq!(
        chinese,
        table_entries(&all),
        "every translation of the tables is served in Chinese"
    );
    let (full, made) = synthetic_tables(&all);
    let (_, full_best, _, served) = first_search(&full);
    assert_eq!(served, made, "every synthetic translation is served");
    let mut parse_ms = f64::MAX;
    for _ in 0..20 {
        let start = Instant::now();
        for (path, text) in all.iter().flat_map(|s| s.docs()) {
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
        // of 7) the median is 7.6 ms with the tables there are and 9.4 ms with every entry
        // translated; twice the second is a regression.
        for (what, ms) in [("", best), (" with every entry translated", full_best)] {
            assert!(
                ms <= 19.0,
                "the first docs search{what} took {ms:.2} ms, over 19 ms"
            );
        }
    }
}
