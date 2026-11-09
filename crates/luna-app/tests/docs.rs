use luna_app::{
    App, CapError, CapabilityDesc, DocFile, Effects, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use serde_json::{Value, json};

const SPIN_DOCS: &str = r#"
[[entry]]
id = "spin.get"
kind = "capability"
summary = "Reads how fast the wheel spins."
since = "0.1.0"
see_also = ["game.spin.speed_up"]

[[entry]]
id = "game.spin.speed_up"
kind = "operation"
summary = "Make the wheel spin faster."
goal = "The wheel turns twice as fast."
steps = ["Read the speed with `spin.get`.", "Double it."]
refs = ["spin.get"]
since = "0.2.0"

[[entry.examples]]
lang = "invoke"
code = '[{"id": "spin.get", "args": {}}]'
"#;

struct Spin;

impl Module for Spin {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            docs: Some("crates/game-spin/docs".into()),
            ..ModuleManifest::new("game.spin", "0.2.0")
        }
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-spin/docs/spin.toml", SPIN_DOCS)]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                title: "Get spin".into(),
                summary: "How fast the wheel spins.".into(),
                ..CapabilityDesc::new("spin.get", Effects::ReadOnly)
            },
            |_, _| Ok(json!({ "speed": 1.0 })),
        )
    }
}

fn spinning() -> App {
    let mut app = App::new();
    app.add_module(Spin).unwrap();
    app
}

fn get(app: &mut App, id: &str) -> Result<Value, CapError> {
    app.invoke("docs.get", json!({ "id": id }))
}

fn search(app: &mut App, args: Value) -> Vec<String> {
    let found = app.invoke("docs.search", args).unwrap();
    let hits = found["hits"].as_array().unwrap();
    hits.iter()
        .map(|h| h["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_module_s_entries_are_served_while_it_is_enabled() {
    let mut app = spinning();
    let got = get(&mut app, "spin.get").unwrap();
    assert_eq!(got["entry"]["summary"], "Reads how fast the wheel spins.");
    assert_eq!(got["module"], "game.spin");
    assert_eq!(got["capability"]["title"], "Get spin");
    assert_eq!(
        search(&mut app, json!({ "query": "wheel spins" }))[0],
        "spin.get"
    );

    app.disable_module("game.spin").unwrap();
    let gone = get(&mut app, "game.spin.speed_up").unwrap_err();
    assert!(matches!(gone, CapError::NotFound(_)), "{gone:?}");
    assert!(search(&mut app, json!({ "query": "wheel spins" })).is_empty());

    app.enable_module("game.spin").unwrap();
    assert!(get(&mut app, "game.spin.speed_up").is_ok());
}

#[test]
fn an_operation_comes_with_the_entries_it_references() {
    let mut app = spinning();
    let got = get(&mut app, "game.spin.speed_up").unwrap();
    assert_eq!(got["entry"]["goal"], "The wheel turns twice as fast.");
    assert_eq!(got["refs"][0]["id"], "spin.get");
    assert_eq!(got["refs"][0]["summary"], "Reads how fast the wheel spins.");
}

#[test]
fn search_filters_by_module_kind_and_since() {
    let mut app = spinning();
    let q = |extra: Value| {
        let mut args = json!({ "query": "spin wheel" });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };
    let ids = search(&mut app, q(json!({})));
    assert!(ids.contains(&"spin.get".into()) && ids.contains(&"game.spin.speed_up".into()));
    assert_eq!(
        search(&mut app, q(json!({ "kind": "operation" }))),
        ["game.spin.speed_up"]
    );
    assert_eq!(
        search(&mut app, q(json!({ "since": "0.2.0" }))),
        ["game.spin.speed_up"]
    );
    assert!(search(&mut app, q(json!({ "module": "luna.core" }))).is_empty());
    assert_eq!(
        search(&mut app, q(json!({ "module": "game.spin", "limit": 1 }))).len(),
        1
    );
}

#[test]
fn an_empty_query_lists_every_entry_that_passes_the_filters_in_id_order() {
    let mut app = spinning();
    assert_eq!(
        search(&mut app, json!({ "query": "", "module": "game.spin" })),
        ["game.spin.speed_up", "spin.get"]
    );
    assert_eq!(
        search(
            &mut app,
            json!({ "query": " ", "kind": "operation", "module": "game.spin" })
        ),
        ["game.spin.speed_up"]
    );
    let all = app.invoke("docs.search", json!({ "query": "" })).unwrap();
    let hits = all["hits"].as_array().unwrap().len();
    assert!(hits > 50, "a listing is not cut at a limit: {hits} hits");
    assert_eq!(all["total"], hits);
}

#[test]
fn the_core_s_entries_load_with_the_app() {
    let mut app = App::new();
    let got = get(&mut app, "ecs.snapshot.save").unwrap();
    assert_eq!(got["module"], "luna.core");
    assert_eq!(got["entry"]["kind"], "capability");
    let guides = json!({ "query": "spawn entity", "kind": "operation" });
    assert_eq!(search(&mut app, guides)[0], "op.ecs.edit_entities");
}

#[test]
fn an_unknown_id_names_the_closest_ones() {
    let mut app = spinning();
    let e = get(&mut app, "spin.gte").unwrap_err();
    assert!(e.to_string().contains("spin.get"), "{e}");
}

#[test]
fn a_capability_without_an_entry_is_still_found_by_its_descriptor() {
    let mut app = App::new();
    app.add_module(Undocumented).unwrap();
    assert_eq!(
        search(&mut app, json!({ "query": "teleports player" }))[0],
        "warp.set"
    );
    let got = get(&mut app, "warp.set").unwrap();
    assert_eq!(got["entry"]["summary"], "Teleports the player.");
}

const DIAL_DOCS: &str = r#"
[[entry]]
id = "dial.turn.set"
kind = "capability"
summary = "Turns the dial: sets the dial's turn."

[[entry]]
id = "game-dial::Dial"
kind = "component"
summary = "Where a dial points; set it to turn the dial."

[[entry.examples]]
lang = "eval"
code = "return 1;"
"#;

struct Dial;

impl Module for Dial {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.dial", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-dial/docs/dial.toml", DIAL_DOCS)]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                title: "Turn dial".into(),
                summary: "Turns the dial.".into(),
                deprecated: Some("Use script.eval: set `game-dial::Dial`.".into()),
                ..CapabilityDesc::new("dial.turn.set", Effects::Mutating)
            },
            |_, _| Ok(json!({})),
        )
    }
}

#[test]
fn search_ranks_eval_examples_above_deprecated_capabilities() {
    let mut app = App::new();
    app.add_module(Dial).unwrap();
    let found = search(
        &mut app,
        json!({ "query": "turn the dial", "module": "game.dial" }),
    );
    assert_eq!(found, ["game-dial::Dial", "dial.turn.set"]);
    let exact = search(&mut app, json!({ "query": "dial.turn.set" }));
    assert_eq!(exact[0], "dial.turn.set", "an exact id still comes first");
    let got = get(&mut app, "dial.turn.set").unwrap();
    assert_eq!(
        got["entry"]["deprecated"],
        "Use script.eval: set `game-dial::Dial`."
    );
}

struct Undocumented;

impl Module for Undocumented {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.warp", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                summary: "Teleports the player.".into(),
                ..CapabilityDesc::new("warp.set", Effects::Mutating)
            },
            |_, _| Ok(json!({})),
        )
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn docs_are_read_from_the_docs_root_when_one_is_set() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("docs-root");
    let dir = root.join("crates/game-spin/docs");
    std::fs::create_dir_all(&dir).unwrap();
    let edited = SPIN_DOCS.replace("Reads how fast", "Tells how fast");
    std::fs::write(dir.join("spin.toml"), edited).unwrap();

    let mut app = spinning();
    app.set_docs_root(Some(root));
    let got = get(&mut app, "spin.get").unwrap();
    assert_eq!(got["entry"]["summary"], "Tells how fast the wheel spins.");

    app.set_docs_root(None);
    let got = get(&mut app, "spin.get").unwrap();
    assert_eq!(got["entry"]["summary"], "Reads how fast the wheel spins.");
}

#[test]
fn the_tokenizer_splits_identifiers_and_makes_cjk_bigrams() {
    use luna_app::tokenize;
    assert_eq!(
        tokenize("render.set_debug_view"),
        ["render", "set", "debug", "view"]
    );
    assert_eq!(
        tokenize("setDebugView HTTPServer luna-ecs::Hierarchy"),
        [
            "set",
            "debug",
            "view",
            "http",
            "server",
            "luna",
            "ecs",
            "hierarchy"
        ]
    );
    assert_eq!(
        tokenize("R5.2 延迟渲染，G-Buffer"),
        ["r5", "2", "延迟", "迟渲", "渲染", "g", "buffer"]
    );
    assert_eq!(tokenize("组"), ["组"]);
}
