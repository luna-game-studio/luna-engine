use luna_app::{
    App, CapError, CapabilityDesc, DocEntry, DocExample, DocFile, Effects, Example, Module,
    ModuleContext, ModuleError, ModuleManifest, parse_operation,
};
use luna_ecs::{ChannelDesc, ComponentDesc, FieldDesc, FieldHint, ScalarKind, Unit};
use serde_json::{Value, json};

const SPEED_UP: &str = r#"+++
id = "game.spin.speed_up"
summary = "Make the wheel spin faster."
keywords = ["spin", "faster"]
refs = ["spin.get"]
see_also = ["spin.get"]
since = "0.2.0"
+++

The wheel turns twice
as fast.

1. Read the speed with `spin.get`.
2. Double it,
   then write it back.

## Example: read the speed

```invoke
[{"id": "spin.get", "args": {}}]
```
"#;

#[test]
fn an_operation_file_gives_its_front_matter_goal_steps_and_examples() {
    let s = |t: &str| t.to_string();
    assert_eq!(
        parse_operation(SPEED_UP).unwrap(),
        DocEntry {
            id: s("game.spin.speed_up"),
            kind: s("operation"),
            summary: s("Make the wheel spin faster."),
            keywords: vec![s("spin"), s("faster")],
            refs: vec![s("spin.get")],
            see_also: vec![s("spin.get")],
            since: s("0.2.0"),
            goal: s("The wheel turns twice as fast."),
            steps: vec![
                s("Read the speed with `spin.get`."),
                s("Double it, then write it back."),
            ],
            examples: vec![DocExample {
                lang: s("invoke"),
                title: s("read the speed"),
                code: s("[{\"id\": \"spin.get\", \"args\": {}}]\n"),
            }],
            ..Default::default()
        }
    );
}

#[test]
fn prose_after_the_steps_and_other_sections_become_details() {
    let text = r#"+++
id = "op.x"
summary = "X."
+++

Goal one.

Goal two.

1. Step one.
2. Step two.

After the steps,
as written.

## Notes

- a note

## Example

```eval
return 1;
```

## Example: a second one

```ts
const x = 1;
```
"#;
    let e = parse_operation(text).unwrap();
    assert_eq!(e.goal, "Goal one.\n\nGoal two.");
    assert_eq!(e.steps, ["Step one.", "Step two."]);
    assert_eq!(
        e.details,
        "After the steps,\nas written.\n\n## Notes\n\n- a note"
    );
    let examples: Vec<(&str, &str, &str)> = (e.examples.iter())
        .map(|x| (x.lang.as_str(), x.title.as_str(), x.code.as_str()))
        .collect();
    assert_eq!(
        examples,
        [
            ("eval", "", "return 1;\n"),
            ("ts", "a second one", "const x = 1;\n")
        ]
    );
}

/// The `line:col: message`s of an operation file that does not parse.
fn refused(text: &str) -> Vec<String> {
    let e = parse_operation(text).unwrap_err();
    e.iter().map(|d| d.to_string()).collect()
}

#[test]
fn a_front_matter_error_names_its_line_in_the_markdown_file() {
    let unclosed = "+++\nid = \"op.x\"\nsummary = \"X.\nkeywords = []\n+++\n\nGoal.\n";
    let found = refused(unclosed);
    assert!(found[0].starts_with("3:"), "{found:?}");
    let typed = "+++\nid = \"op.x\"\nsummary = \"X.\"\n\nkeywords = \"x\"\n+++\n\nGoal.\n";
    let found = refused(typed);
    assert!(found[0].starts_with("5:"), "{found:?}");
}

#[test]
fn an_unknown_front_matter_key_names_the_keys_an_operation_takes() {
    let text = "+++\nid = \"op.x\"\nsummary = \"X.\"\nauthor = \"me\"\n+++\n\nGoal.\n";
    assert_eq!(
        refused(text),
        [
            "4:1: unknown key `author`; known keys: `id`, `summary`, `keywords`, `refs`, \
             `see_also`, `since`, `deprecated`"
        ]
    );
}

#[test]
fn a_dashed_front_matter_block_is_refused_naming_plus_lines() {
    let text = "---\nid = \"op.x\"\nsummary = \"X.\"\n---\n\nGoal.\n";
    let found = refused(text);
    assert!(
        found[0].starts_with("1:1:") && found[0].contains("`+++`"),
        "{found:?}"
    );
}

#[test]
fn a_file_without_front_matter_or_with_a_first_level_heading_is_refused() {
    let found = refused("Goal.\n\n1. Step.\n");
    assert!(
        found[0].starts_with("1:1:") && found[0].contains("front matter"),
        "{found:?}"
    );
    let titled = "+++\nid = \"op.x\"\nsummary = \"X.\"\n+++\n\n# X\n\nGoal.\n";
    let found = refused(titled);
    assert!(
        found[0].starts_with("6:1:") && found[0].contains("summary"),
        "{found:?}"
    );
}

#[test]
fn a_file_with_crlf_line_ends_reads_as_with_lf_ones() {
    let crlf = SPEED_UP.replace('\n', "\r\n") + "\r\nThe wheel has\r\nno brake.\r\n";
    let lf = format!("{SPEED_UP}\nThe wheel has\nno brake.\n");
    let e = parse_operation(&crlf).unwrap();
    assert_eq!(e, parse_operation(&lf).unwrap());
    assert!(!e.details.contains('\r'), "{:?}", e.details);
}

#[test]
fn a_step_holding_a_list_a_code_block_or_a_second_paragraph_is_refused_naming_its_line() {
    let step = "2. Double it,\n   then write it back.";
    let with = |inside: &str| SPEED_UP.replace(step, &format!("2. Double it.\n{inside}"));
    let one = "a step is a single paragraph, without lists, code blocks or more paragraphs";
    let list = with("   - then write it back.");
    assert_eq!(
        refused(&list),
        [format!("15:1: step 2 holds more than its text: {one}")]
    );
    let code = with("\n   ```invoke\n   []\n   ```");
    assert_eq!(
        refused(&code),
        [format!("16:1: step 2 holds more than its text: {one}")]
    );
    let more = with("\n   Then write it back.");
    assert_eq!(
        refused(&more),
        [format!("16:1: step 2 holds more than its text: {one}")]
    );
    let loose = SPEED_UP.replace("\n2. Double", "\n\n2. Double");
    assert_eq!(parse_operation(&loose).unwrap().steps.len(), 2);
}

/// The spin module's API table: `get` reads a wheel's speed, `reset` (deprecated) its wheel.
const SPIN_API: &str = r#"{
  "api": {"name": "game.spin.v1", "minor": 1},
  "functions": [
    {"name": "get", "since": 1, "thread": "chunk", "status": ["OK", "NOT_FOUND", "INVALID"],
     "input": {"name": "game-spin::SpinRef", "size": 8, "align": 8,
               "fields": [{"name": "target", "offset": 0, "kind": "entity", "count": 1}]},
     "output": {"name": "game-spin::Speed", "size": 8, "align": 4,
                "fields": [{"name": "speed", "offset": 0, "kind": "f32", "count": 1},
                           {"name": "turns", "offset": 4, "kind": "u32", "count": 1}]}},
    {"name": "reset", "since": 0, "thread": "exclusive", "status": ["OK"],
     "deprecated": "Set the speed with script.eval.",
     "input": {"name": "game-spin::SpinRef", "size": 8, "align": 8,
               "fields": [{"name": "target", "offset": 0, "kind": "entity", "count": 1}]},
     "output": {"name": "game-spin::Wheel", "size": 24, "align": 4,
                "fields": [{"name": "angle", "offset": 0, "kind": "f32", "count": 1},
                           {"name": "speed", "offset": 4, "kind": "f32", "count": 1},
                           {"name": "spokes", "offset": 8, "kind": "u32", "count": 4}]}}
  ]
}"#;

const GET_FILE: &str = "api/game.spin.v1/get.md";
const GET: &str = r#"+++
id = "game.spin.v1.get"
summary = "How fast it turns."
+++

Reads the speed.

## Params

- `target`: What turns.

## Returns

- `speed`: Turns per second.

## Errors

- `NOT_FOUND`: `target` turns nothing.
"#;

const RESET: &str = "+++\nid = \"game.spin.v1.reset\"\nsummary = \"Stops it.\"\n+++\n";

/// The layout of the spin module's wheel, and of the record of its `Turned` channel: an angle in
/// radians, a speed and four spokes.
fn wheel_desc(name: &str) -> ComponentDesc {
    let field = |name: &str, offset, kind, count, hint| FieldDesc {
        name: name.into(),
        offset,
        kind,
        count,
        hint,
    };
    ComponentDesc {
        name: name.into(),
        size: 24,
        align: 4,
        fields: vec![
            field("angle", 0, ScalarKind::F32, 1, FieldHint::Unit(Unit::Rad)),
            field("speed", 4, ScalarKind::F32, 1, FieldHint::None),
            field("spokes", 8, ScalarKind::U32, 4, FieldHint::None),
        ],
        ..Default::default()
    }
}

/// The spin module, with doc files beyond its reference entries and its operation.
struct Spin(Vec<DocFile>);

impl Module for Spin {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            docs: Some("crates/game-spin/docs".into()),
            ..ModuleManifest::new("game.spin", "0.2.0").provides_api("game.spin.v1", 1)
        }
    }
    fn docs(&self) -> Vec<DocFile> {
        let mut files = vec![
            ("crates/game-spin/docs/speed_up.md", SPEED_UP),
            ("crates/game-spin/docs/api/game.spin.v1/get.md", GET),
            ("crates/game-spin/docs/api/game.spin.v1/reset.md", RESET),
        ];
        for f in &self.0 {
            match files.iter_mut().find(|g| g.0 == f.0) {
                Some(g) => *g = *f,
                None => files.push(*f),
            }
        }
        files
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let settings = ctx.singleton();
        let registry = ctx.registry();
        let wheel = registry.register_dynamic(wheel_desc("game-spin::Wheel"))?;
        registry.insert_raw(settings, &[(wheel, &[0; 24])])?;
        let marks = registry.register_blob("game-spin::marks");
        registry.set_blob(settings, marks, &b"1"[..]);
        registry.register_channel(ChannelDesc {
            record: wheel_desc("game-spin::Turned"),
            capacity: 8,
            payload_bytes: 0,
        })?;
        ctx.provide(
            luna_app::ApiDesc::parse(SPIN_API).map_err(ModuleError::Failed)?,
            |_| 0,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Get spin".into(),
                summary: "Reads how fast the wheel spins.".into(),
                description: "Gives the wheel's `speed`.".into(),
                input_schema: json!({ "type": "object", "properties": {
                    "wheel": { "type": "integer", "description": "The wheel's entity." } } }),
                examples: vec![Example::new(json!({}), "the speed now")],
                since: "0.1.0".into(),
                docs: vec!["game.spin.speed_up".into()],
                ..CapabilityDesc::new("spin.get", Effects::ReadOnly)
            },
            |_, _| Ok(json!({ "speed": 1.0 })),
        )
    }
}

fn spinning() -> App {
    spinning_with(&[])
}

/// The spin module with these doc files too, by name in its docs directory; one named as a
/// default file replaces it.
fn spinning_with(files: &[(&str, &str)]) -> App {
    let files = files.iter().map(|(name, text)| {
        let path: &'static str = format!("crates/game-spin/docs/{name}").leak();
        (path, text.to_string().leak() as &'static str)
    });
    let mut app = App::new();
    app.add_module(Spin(files.collect())).unwrap();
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
}

#[test]
fn a_disabled_module_s_entries_stay_searchable_with_enabled_false() {
    let mut app = spinning();
    app.disable_module("game.spin").unwrap();
    let found = hits(&mut app, json!({ "query": "wheel spins" }));
    assert_eq!(
        (&found[0]["id"], &found[0]["enabled"]),
        (&json!("spin.get"), &json!(false))
    );
    let got = get(&mut app, "spin.get").unwrap();
    assert_eq!(got["entry"]["summary"], "Reads how fast the wheel spins.");
    assert_eq!(
        (&got["module"], &got["enabled"]),
        (&json!("game.spin"), &json!(false))
    );
    let speed_up = get(&mut app, "game.spin.speed_up").unwrap();
    assert_eq!(speed_up["enabled"], false);
    let api = get(&mut app, "game.spin.v1.get").unwrap();
    assert_eq!(
        api["entry"]["params"][0]["type"], "entity",
        "kept as joined with its table"
    );

    app.enable_module("game.spin").unwrap();
    assert_eq!(
        get(&mut app, "game.spin.speed_up").unwrap()["enabled"],
        true
    );
}

#[test]
fn search_hits_and_docs_get_carry_enabled() {
    let mut app = spinning();
    let found = hits(&mut app, json!({ "query": "" }));
    assert!(found.iter().all(|h| h["enabled"] == true), "{found:?}");
    assert_eq!(get(&mut app, "spin.get").unwrap()["enabled"], true);
    assert_eq!(get(&mut app, "docs.get").unwrap()["enabled"], true);
    app.disable_module("game.spin").unwrap();
    let found = hits(&mut app, json!({ "query": "", "module": "game.spin" }));
    assert!(!found.is_empty());
    assert!(found.iter().all(|h| h["enabled"] == false), "{found:?}");
    assert!(found.iter().all(|h| h["loaded"] == true), "{found:?}");
    assert_eq!(get(&mut app, "spin.get").unwrap()["loaded"], true);
    let core = hits(&mut app, json!({ "query": "docs.get" }));
    assert_eq!(
        (&core[0]["id"], &core[0]["enabled"]),
        (&json!("docs.get"), &json!(true))
    );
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
    // The API entries' `since` is their table's version, 1.1 and 1.0.
    assert_eq!(
        search(&mut app, q(json!({ "since": "0.2.0" }))),
        [
            "game.spin.speed_up",
            "game.spin.v1.get",
            "game.spin.v1.reset"
        ]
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
        [
            "game.spin",
            "game.spin.speed_up",
            "game.spin.v1.get",
            "game.spin.v1.reset",
            "spin.get"
        ]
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

const DIAL_FILE: &str = "+++\nid = \"game-dial::Dial\"\n\
                         summary = \"Where a dial points; set it to turn the dial.\"\n+++\n\n\
                         ## Example\n\n```eval\nreturn 1;\n```\n";

struct Dial;

impl Module for Dial {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.dial", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-dial/docs/component/Dial.md", DIAL_FILE)]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry()
            .register_dynamic(ComponentDesc::opaque("game-dial::Dial", 4, 4))?;
        ctx.capability(
            CapabilityDesc {
                title: "Turn dial".into(),
                summary: "Turns the dial: sets the dial's turn.".into(),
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
    let edited = SPEED_UP.replace("Make the wheel", "Have the wheel");
    std::fs::write(dir.join("speed_up.md"), edited).unwrap();

    let mut app = spinning();
    app.set_docs_root(Some(root));
    let got = get(&mut app, "game.spin.speed_up").unwrap();
    assert_eq!(got["entry"]["summary"], "Have the wheel spin faster.");

    app.set_docs_root(None);
    let got = get(&mut app, "game.spin.speed_up").unwrap();
    assert_eq!(got["entry"]["summary"], "Make the wheel spin faster.");
}

#[test]
fn an_api_entry_file_gives_its_param_and_result_descriptions_with_types_from_the_description() {
    let mut app = spinning();
    let e = &get(&mut app, "game.spin.v1.get").unwrap()["entry"];
    assert_eq!(e["kind"], "api");
    assert_eq!(e["summary"], "How fast it turns.");
    assert_eq!(e["details"], "Reads the speed.");
    assert_eq!(
        e["params"],
        json!([{"name": "target", "type": "entity", "summary": "What turns."}])
    );
    assert_eq!(e["returns"], "game-spin::Speed");
    assert_eq!(
        e["fields"],
        json!([{"name": "speed", "type": "f32", "summary": "Turns per second."},
               {"name": "turns", "type": "u32"}])
    );
}

#[test]
fn an_api_entry_s_statuses_since_and_deprecation_come_from_the_description() {
    let mut app = spinning();
    let e = &get(&mut app, "game.spin.v1.get").unwrap()["entry"];
    assert_eq!(
        e["errors"],
        json!([{"status": "NOT_FOUND", "when": "`target` turns nothing."},
               {"status": "INVALID"}])
    );
    assert_eq!(e["since"], "1.1", "table v1, minor 1");
    assert!(e.get("deprecated").is_none(), "{e}");
    let e = &get(&mut app, "game.spin.v1.reset").unwrap()["entry"];
    assert_eq!(e["since"], "1.0");
    assert_eq!(e["deprecated"], "Set the speed with script.eval.");
    assert!(e.get("errors").is_none(), "only OK: {e}");
}

#[test]
fn an_api_entry_without_items_is_served_with_its_params_and_results_types() {
    let bare = "+++\nid = \"game.spin.v1.get\"\nsummary = \"How fast it turns.\"\n+++\n";
    let mut app = spinning_with(&[(GET_FILE, bare)]);
    let e = &get(&mut app, "game.spin.v1.get").unwrap()["entry"];
    assert_eq!(e["params"], json!([{"name": "target", "type": "entity"}]));
    assert_eq!(e["returns"], "game-spin::Speed");
    assert_eq!(
        e["fields"],
        json!([{"name": "speed", "type": "f32"}, {"name": "turns", "type": "u32"}])
    );
    assert_eq!(
        e["errors"],
        json!([{"status": "NOT_FOUND"}, {"status": "INVALID"}])
    );
}

#[test]
fn an_output_record_with_its_own_component_file_takes_no_returns_section() {
    let mut app = spinning();
    let e = &get(&mut app, "game.spin.v1.reset").unwrap()["entry"];
    assert_eq!(e["returns"], "game-spin::Wheel");
    assert!(e.get("fields").is_none(), "its own entry has them: {e}");
    let returns = format!("{RESET}\n## Returns\n\n- `angle`: Where it points.\n");
    let files = [("api/game.spin.v1/reset.md", returns.leak() as &str)];
    let problems = luna_app::testing::check_docs(|| spinning_with(&files), "game.spin");
    let problems = problems.unwrap_err();
    assert!(
        problems.iter().any(|p| p.contains(
            "reset.md:6:1: game-spin::Wheel has its own entry, so reset's file takes no \
             `## Returns`"
        )),
        "{problems:?}"
    );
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

/// The FNV-1a 64 hash of an English view, the text a translation is made from under the keys a
/// translation uses, as a `source`.
fn hash(view: Value) -> String {
    format!(
        "{:016x}",
        luna_data::json::from_value(&view).unwrap().hash64()
    )
}

/// `SPEED_UP`'s `source`: its view holds its examples' titles, counted from 1, and no code.
fn speed_up_source() -> String {
    hash(json!({
        "summary": "Make the wheel spin faster.",
        "keywords": ["spin", "faster"],
        "goal": "The wheel turns twice as fast.",
        "steps": ["Read the speed with `spin.get`.", "Double it, then write it back."],
        "examples": {"1": {"title": "read the speed"}},
    }))
}

/// The table translating `SPEED_UP` into Chinese, made from the English that hashes to
/// `source`; with `body`, its goal, steps and example title translated too.
fn speed_up_zh(source: &str, body: bool) -> String {
    let keys = "goal = '''\n轮子转速提高到两倍。\n'''\n\
                steps = [\"用 `spin.get` 读取转速。\", \"把它翻倍，再写回去。\"]\n\
                examples.1.title = \"读取转速\"\n";
    format!(
        "[\"game.spin.speed_up\"]\nsummary = \"让轮子转得更快。\"\n\
         keywords = [\"转速\", \"加速\"]\n{}source = \"{source}\"\n",
        if body { keys } else { "" }
    )
}

/// The spin module's Chinese table.
const TABLE: &str = "zh-CN.docs.toml";

fn get_in(app: &mut App, id: &str, lang: &str) -> Result<Value, CapError> {
    app.invoke("docs.get", json!({ "id": id, "lang": lang }))
}

/// `docs.search`'s hits for `args`.
fn hits(app: &mut App, args: Value) -> Vec<Value> {
    let found = app.invoke("docs.search", args).unwrap();
    found["hits"].as_array().unwrap().clone()
}

#[test]
fn an_operation_translation_in_the_table_serves_its_summary_goal_steps_and_example_titles() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(e["lang"], "zh-CN");
    assert_eq!(e["summary"], "让轮子转得更快。");
    assert_eq!(e["goal"], "轮子转速提高到两倍。");
    assert_eq!(
        e["steps"],
        json!(["用 `spin.get` 读取转速。", "把它翻倍，再写回去。"])
    );
    assert_eq!(e["examples"][0]["title"], "读取转速");
    assert_eq!(e["keywords"], json!(["转速", "加速"]));
    assert_eq!(
        e["refs"],
        json!(["spin.get"]),
        "refs are the English file's"
    );
    assert!(e.get("stale").is_none(), "{e}");
    let found = hits(
        &mut app,
        json!({ "query": "wheel faster", "lang": "zh-CN" }),
    );
    let hit = found
        .iter()
        .find(|h| h["id"] == "game.spin.speed_up")
        .unwrap();
    assert_eq!(
        (&hit["summary"], &hit["lang"]),
        (&json!("让轮子转得更快。"), &json!("zh-CN"))
    );
}

#[test]
fn an_entry_without_a_translation_is_served_in_english_with_lang_en() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "spin.get", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("en"), &json!("Reads how fast the wheel spins."))
    );
    let e = &get(&mut app, "game.spin.speed_up").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("en"), &json!("Make the wheel spin faster."))
    );
    let found = hits(&mut app, json!({ "query": "wheel spins", "lang": "zh-CN" }));
    let hit = found.iter().find(|h| h["id"] == "spin.get").unwrap();
    assert_eq!(hit["lang"], "en");
}

#[test]
fn a_summary_only_translation_serves_the_english_goal_steps_and_details() {
    let english = format!("{SPEED_UP}\nThe wheel has no brake.\n");
    let zh = speed_up_zh(&speed_up_source(), false);
    let mut app = spinning_with(&[("speed_up.md", &english), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("zh-CN"), &json!("让轮子转得更快。"))
    );
    assert_eq!(e["goal"], "The wheel turns twice as fast.");
    assert_eq!(e["steps"][1], "Double it, then write it back.");
    assert_eq!(e["details"], "The wheel has no brake.");
    assert_eq!(e["examples"][0]["title"], "read the speed");
}

#[test]
fn a_key_left_out_serves_that_field_in_english() {
    let zh = format!(
        "[\"game.spin.speed_up\"]\nsummary = \"让轮子转得更快。\"\ngoal = \"轮子转速提高到两倍。\"\n\
         source = \"{}\"\n",
        speed_up_source()
    );
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["summary"], &e["goal"]),
        (&json!("让轮子转得更快。"), &json!("轮子转速提高到两倍。"))
    );
    assert_eq!(e["keywords"], json!(["spin", "faster"]));
    assert_eq!(e["steps"][0], "Read the speed with `spin.get`.");
    assert_eq!(e["examples"][0]["title"], "read the speed");
}

#[test]
fn a_multi_line_goal_string_is_served_without_its_closing_line_end() {
    let zh = format!(
        "[\"game.spin.speed_up\"]\nsummary = \"让轮子转得更快。\"\n\
         goal = \'\'\'\n轮子转速提高到两倍。\n\n它没有刹车。\n\'\'\'\nsource = \"{}\"\n",
        speed_up_source()
    );
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(e["goal"], "轮子转速提高到两倍。\n\n它没有刹车。");
}

#[test]
fn a_changed_example_s_code_leaves_its_translation_fresh_and_serves_the_new_code() {
    let english = SPEED_UP.replace("\"args\": {}", "\"args\": {\"x\": 1}");
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[("speed_up.md", &english), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert!(e.get("stale").is_none(), "{e}");
    assert_eq!(e["examples"][0]["title"], "读取转速");
    assert_eq!(
        e["examples"][0]["code"],
        "[{\"id\": \"spin.get\", \"args\": {\"x\": 1}}]\n"
    );
}

#[test]
fn example_titles_are_counted_from_one() {
    let english = format!("{SPEED_UP}\n## Example: read it twice\n\n```invoke\n[]\n```\n");
    let zh = format!(
        "[\"game.spin.speed_up\"]\nsummary = \"让轮子转得更快。\"\nexamples.2.title = \"读两次\"\n\
         source = \"{}\"\n",
        hash(json!({
            "summary": "Make the wheel spin faster.",
            "keywords": ["spin", "faster"],
            "goal": "The wheel turns twice as fast.",
            "steps": ["Read the speed with `spin.get`.", "Double it, then write it back."],
            "examples": {"1": {"title": "read the speed"}, "2": {"title": "read it twice"}},
        }))
    );
    let mut app = spinning_with(&[("speed_up.md", &english), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert!(e.get("stale").is_none(), "{e}");
    let titles: Vec<&str> = (e["examples"].as_array().unwrap().iter())
        .map(|x| x["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["read the speed", "读两次"]);
}

#[test]
fn an_entry_breaking_a_rule_is_left_out_and_the_rest_of_its_table_is_served() {
    let zh = speed_up_zh(&speed_up_source(), false)
        + "\n[\"game.spin.slow_down\"]\nsummary = \"让轮子转得更慢。\"\nrefs = [\"spin.get\"]\n\
           source = \"0000000000000000\"\n";
    let mut app = spinning_with(&[("slow_down.md", SLOW_DOWN), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.slow_down", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("en"), &json!("Make the wheel spin slower."))
    );
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(e["summary"], "让轮子转得更快。");
}

/// A hot module documented by the files of `dir`, read when it loads.
struct Hot(String);

impl Module for Hot {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            build: luna_app::Build::Native,
            ..ModuleManifest::new("game.spin", "0.2.0").docs_dir(self.0.clone())
        }
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_hot_module_s_table_is_read_from_its_docs_directory_at_load() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hot-table/docs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("speed_up.md"), SPEED_UP).unwrap();
    std::fs::write(dir.join(TABLE), speed_up_zh(&speed_up_source(), true)).unwrap();
    let mut app = App::new();
    app.add_module(Hot(dir.display().to_string())).unwrap();
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["goal"]),
        (&json!("zh-CN"), &json!("轮子转速提高到两倍。"))
    );
    assert!(e.get("stale").is_none(), "{e}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_table_edited_under_the_docs_root_is_served_without_a_rebuild() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("docs-root-table");
    let dir = root.join("crates/game-spin/docs");
    std::fs::create_dir_all(&dir).unwrap();
    let zh = speed_up_zh(&speed_up_source(), false);
    std::fs::write(dir.join(TABLE), zh.replace("更快", "更快些")).unwrap();
    let mut app = spinning_with(&[(TABLE, &zh)]);
    app.set_docs_root(Some(root));
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(e["summary"], "让轮子转得更快些。");
}

#[test]
fn a_markdown_file_named_with_a_language_tag_is_read_as_an_operation() {
    let mut app = spinning_with(&[("slow_down.zh-CN.md", SLOW_DOWN)]);
    let e = &get_in(&mut app, "game.spin.slow_down", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["kind"], &e["goal"]),
        (
            &json!("en"),
            &json!("operation"),
            &json!("The wheel turns half as fast.")
        )
    );
}

#[test]
fn example_code_is_always_the_english_entry_s() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(e["examples"][0]["title"], "读取转速");
    assert_eq!(
        e["examples"][0]["code"],
        "[{\"id\": \"spin.get\", \"args\": {}}]\n"
    );
}

#[test]
fn a_translation_whose_source_is_not_the_english_hash_is_served_stale() {
    let old = speed_up_zh("0123456789abcdef", true);
    let mut app = spinning_with(&[(TABLE, &old)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["summary"], &e["stale"]),
        (&json!("让轮子转得更快。"), &json!(true))
    );
    let found = hits(&mut app, json!({ "query": "转速", "lang": "zh-CN" }));
    assert_eq!(
        (&found[0]["id"], &found[0]["stale"]),
        (&json!("game.spin.speed_up"), &json!(true))
    );
    let fresh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &fresh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap()["entry"];
    assert!(e.get("stale").is_none(), "{e}");
}

#[test]
fn lang_resolves_to_a_served_language_of_its_language_and_script() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    for (asked, served) in [
        ("zh", "zh-CN"),
        ("zh-Hans", "zh-CN"),
        ("zh-CN", "zh-CN"),
        ("zh-SG", "zh-CN"),
        ("zh-Hans-TW", "zh-CN"),
        ("zh-TW", "en"),
        ("zh-HK", "en"),
        ("fr", "en"),
        ("en-GB", "en"),
    ] {
        let e = &get_in(&mut app, "game.spin.speed_up", asked).unwrap()["entry"];
        assert_eq!(e["lang"], served, "{asked}");
    }
}

#[test]
fn a_posix_language_tag_is_invalid_and_names_the_bcp47_form() {
    let mut app = spinning();
    let e = get_in(&mut app, "game.spin.speed_up", "zh_CN").unwrap_err();
    assert!(
        matches!(&e, CapError::InvalidArgs(m) if m.contains("zh-CN")),
        "{e:?}"
    );
    let e = app
        .invoke(
            "docs.search",
            json!({ "query": "spin", "lang": "en_US.UTF-8" }),
        )
        .unwrap_err();
    assert!(
        matches!(&e, CapError::InvalidArgs(m) if m.contains("en-US")),
        "{e:?}"
    );
}

#[test]
fn a_chinese_query_finds_an_entry_through_its_translation_and_serves_it_in_the_language_asked_for()
{
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let english = hits(&mut app, json!({ "query": "加速" }));
    assert_eq!(english[0]["id"], "game.spin.speed_up");
    assert_eq!(
        (&english[0]["lang"], &english[0]["summary"]),
        (&json!("en"), &json!("Make the wheel spin faster."))
    );
    let chinese = hits(&mut app, json!({ "query": "加速", "lang": "zh-CN" }));
    assert_eq!(
        (&chinese[0]["lang"], &chinese[0]["summary"]),
        (&json!("zh-CN"), &json!("让轮子转得更快。"))
    );
}

#[test]
fn hits_of_one_entry_in_two_languages_merge_into_one_hit() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let found = app
        .invoke(
            "docs.search",
            json!({ "query": "faster 加速", "module": "game.spin" }),
        )
        .unwrap();
    let ids: Vec<&str> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids.iter().filter(|i| **i == "game.spin.speed_up").count(),
        1,
        "{ids:?}"
    );
    assert_eq!(found["total"], ids.len());
    let listing = search(&mut app, json!({ "query": "", "module": "game.spin" }));
    let api = ["game.spin.v1.get", "game.spin.v1.reset"];
    let ops = ["game.spin", "game.spin.speed_up"];
    assert_eq!(listing, [&ops[..], &api[..], &["spin.get"]].concat());
}

#[test]
fn english_hits_keep_their_order_when_another_entry_is_translated() {
    let query = json!({ "query": "read the speed of the wheel spin" });
    let untranslated = search(&mut spinning(), query.clone());
    let zh = speed_up_zh(&speed_up_source(), true);
    let translated = search(&mut spinning_with(&[(TABLE, &zh)]), query);
    assert!(untranslated.len() > 2, "{untranslated:?}");
    assert_eq!(translated, untranslated);
}

const SLOW_DOWN: &str = r#"+++
id = "game.spin.slow_down"
summary = "Make the wheel spin slower."
refs = ["game.spin.speed_up", "spin.get"]
+++

The wheel turns half as fast.

1. Halve the speed.
"#;

#[test]
fn docs_get_serves_refs_in_the_language_and_the_capability_descriptor_in_english() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh), ("slow_down.md", SLOW_DOWN)]);
    let got = get_in(&mut app, "game.spin.slow_down", "zh-CN").unwrap();
    assert_eq!(got["entry"]["lang"], "en", "no translation of its own");
    assert_eq!(
        (&got["refs"][0]["lang"], &got["refs"][0]["summary"]),
        (&json!("zh-CN"), &json!("让轮子转得更快。"))
    );
    assert_eq!(got["refs"][1]["lang"], "en");
    let cap = get_in(&mut app, "spin.get", "zh-CN").unwrap();
    assert_eq!(cap["capability"]["title"], "Get spin");
}

/// An operation far longer than the others, so its English document's length weighs on its
/// score.
fn drift() -> String {
    let friction = "Friction takes a little of the speed away each frame. ".repeat(60);
    format!(
        "+++\nid = \"game.spin.drift\"\nsummary = \"Let the wheel drift to a stop.\"\n\
         keywords = [\"drift\"]\n+++\n\nThe wheel slows down on its own.\n\n\
         1. Stop driving it.\n\n{friction}\n"
    )
}

const DRIFT_ZH: &str = "[\"game.spin.drift\"]\nsummary = \"让轮子自己慢慢停下。\"\n\
                        keywords = [\"滑行\"]\nsource = \"0000000000000000\"\n";

#[test]
fn a_translation_changes_no_english_score_of_its_entry() {
    let drift = drift();
    let query = json!({ "query": "drift spin" });
    let english = hits(&mut spinning_with(&[("drift.md", &drift)]), query.clone());
    let both = [("drift.md", drift.as_str()), (TABLE, DRIFT_ZH)];
    let translated = hits(&mut spinning_with(&both), query);
    assert!(
        english.iter().any(|h| h["id"] == "game.spin.drift"),
        "{english:?}"
    );
    assert_eq!(translated, english);
}

#[test]
fn an_operation_below_a_dotted_directory_of_a_windows_path_is_english() {
    let zh = "[\"game.spin.slow_down\"]\nsummary = \"让轮子转得更慢。\"\n\
              source = \"0000000000000000\"\n";
    let mut app = spinning_with(&[
        ("john.smith\\slow_down.md", SLOW_DOWN),
        ("john.smith\\zh-CN.docs.toml", zh),
    ]);
    let got = get_in(&mut app, "game.spin.slow_down", "zh-CN").unwrap();
    assert_eq!(
        (&got["entry"]["lang"], &got["entry"]["summary"]),
        (&json!("zh-CN"), &json!("让轮子转得更慢。"))
    );
}

/// A second module with an operation of the spin module's id and a translation of it.
struct Rival(&'static str);

impl Module for Rival {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            docs: Some("crates/game-rival/docs".into()),
            ..ModuleManifest::new("game.rival", "0.1.0")
        }
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![
            ("crates/game-rival/docs/speed_up.md", SPEED_UP),
            ("crates/game-rival/docs/zh-CN.docs.toml", self.0),
        ]
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[test]
fn a_translation_from_the_module_whose_entry_lost_its_id_is_not_served() {
    let zh = speed_up_zh(&speed_up_source(), false).leak();
    let mut app = spinning();
    app.add_module(Rival(zh)).unwrap();
    let found = hits(&mut app, json!({ "query": "faster", "lang": "zh-CN" }));
    let hit = found.iter().find(|h| h["id"] == "game.spin.speed_up");
    let english = (&json!("en"), &json!("Make the wheel spin faster."));
    assert_eq!(hit.map(|h| (&h["lang"], &h["summary"])), Some(english));
    let got = get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap();
    assert_eq!((&got["entry"]["lang"], &got["entry"]["summary"]), english);
}

/// The wheel component's file: front matter, details, two of its three fields described (in
/// another order than the descriptor's) and an example.
const WHEEL: &str = r#"+++
id = "game-spin::Wheel"
summary = "A wheel that spins."
keywords = ["wheel", "rotor"]
see_also = ["spin.get"]
since = "0.2.0"
+++

The wheel turns about its axle,
`speed` radians each second.

## Fields

- `speed`: How fast it turns,
  in radians a second.
- `angle`: How far it has turned.

## Example: read the wheel

```eval
return 1;
```
"#;

/// The spin module's wheel file, by its name in the docs directory.
const WHEEL_FILE: &str = "component/Wheel.md";

#[test]
fn a_component_file_gives_its_summary_details_field_descriptions_and_examples() {
    let mut app = spinning_with(&[(WHEEL_FILE, WHEEL)]);
    let got = get(&mut app, "game-spin::Wheel").unwrap();
    assert_eq!(got["module"], "game.spin");
    let e = &got["entry"];
    assert_eq!(
        (&e["kind"], &e["summary"], &e["lang"]),
        (
            &json!("component"),
            &json!("A wheel that spins."),
            &json!("en")
        )
    );
    assert_eq!(
        e["details"],
        "The wheel turns about its axle,\n`speed` radians each second."
    );
    assert_eq!(e["keywords"], json!(["wheel", "rotor"]));
    assert_eq!(e["see_also"], json!(["spin.get"]));
    assert_eq!(e["since"], "0.2.0");
    assert_eq!(e["fields"][0]["summary"], "How far it has turned.");
    assert_eq!(
        e["fields"][1]["summary"],
        "How fast it turns, in radians a second."
    );
    assert_eq!(
        e["examples"],
        json!([{ "lang": "eval", "title": "read the wheel", "code": "return 1;\n" }])
    );
    assert_eq!(
        search(&mut app, json!({ "query": "rotor", "kind": "component" })),
        ["game-spin::Wheel"]
    );
}

#[test]
fn field_names_types_counts_and_units_come_from_the_descriptor() {
    let bare = "+++\nid = \"game-spin::Wheel\"\nsummary = \"A wheel that spins.\"\n+++\n";
    let mut app = spinning_with(&[(WHEEL_FILE, bare)]);
    let e = &get(&mut app, "game-spin::Wheel").unwrap()["entry"];
    assert_eq!(
        e["fields"],
        json!([
            { "name": "angle", "type": "f32", "unit": "rad" },
            { "name": "speed", "type": "f32" },
            { "name": "spokes", "type": "u32[4]" },
        ])
    );
}

#[test]
fn a_field_without_an_item_is_served_with_its_type_and_no_summary() {
    let mut app = spinning_with(&[(WHEEL_FILE, WHEEL)]);
    let e = &get(&mut app, "game-spin::Wheel").unwrap()["entry"];
    assert_eq!(
        e["fields"][2],
        json!({ "name": "spokes", "type": "u32[4]" })
    );
}

#[test]
fn fields_are_served_in_the_descriptor_s_order_whatever_the_file_s_order() {
    let mut app = spinning_with(&[(WHEEL_FILE, WHEEL)]);
    let e = &get(&mut app, "game-spin::Wheel").unwrap()["entry"];
    let names: Vec<&str> = (e["fields"].as_array().unwrap().iter())
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["angle", "speed", "spokes"]);
}

#[test]
fn a_channel_file_is_read_like_a_component_s_over_its_record() {
    let turned = "+++\nid = \"game-spin::Turned\"\nsummary = \"Sent when the wheel turns.\"\n+++\n\n\
                  One event a turn.\n\n## Fields\n\n- `angle`: Where it stopped.\n";
    let mut app = spinning_with(&[("channel/Turned.md", turned)]);
    let e = &get(&mut app, "game-spin::Turned").unwrap()["entry"];
    assert_eq!(
        (&e["kind"], &e["summary"], &e["details"]),
        (
            &json!("channel"),
            &json!("Sent when the wheel turns."),
            &json!("One event a turn.")
        )
    );
    assert_eq!(
        e["fields"],
        json!([
            { "name": "angle", "type": "f32", "unit": "rad", "summary": "Where it stopped." },
            { "name": "speed", "type": "f32" },
            { "name": "spokes", "type": "u32[4]" },
        ])
    );
}

#[test]
fn prose_outside_the_fields_and_example_sections_is_the_details() {
    let text = "+++\nid = \"game-spin::Wheel\"\nsummary = \"A wheel that spins.\"\n+++\n\n\
                First paragraph.\n\n1. A numbered list\n2. is prose here.\n\n\
                ## Fields\n\n- `angle`: How far it has turned.\n\n\
                ## Notes\n\n- a note\n\n\
                ## Example\n\n```ts\nconst x = 1;\n```\n\nAfter the example.\n";
    let mut app = spinning_with(&[(WHEEL_FILE, text)]);
    let e = &get(&mut app, "game-spin::Wheel").unwrap()["entry"];
    assert_eq!(
        e["details"],
        "First paragraph.\n\n1. A numbered list\n2. is prose here.\n\n## Notes\n\n- a note\n\n\
         After the example."
    );
    assert!(e.get("goal").is_none() && e.get("steps").is_none(), "{e}");
    assert_eq!(e["fields"][0]["summary"], "How far it has turned.");
    assert_eq!(e["examples"][0]["code"], "const x = 1;\n");
}

/// A hot module registering the wheel, documented by the files of `dir`, read when it loads.
struct HotWheel(String);

impl Module for HotWheel {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            build: luna_app::Build::Native,
            ..ModuleManifest::new("game.spin", "0.2.0").docs_dir(self.0.clone())
        }
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        registry.register_dynamic(wheel_desc("game-spin::Wheel"))?;
        registry.register_channel(ChannelDesc {
            record: wheel_desc("game-spin::Turned"),
            capacity: 8,
            payload_bytes: 0,
        })?;
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_hot_module_s_component_files_are_read_from_its_docs_directory_at_load() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hot-component/docs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("component")).unwrap();
    std::fs::create_dir_all(dir.join("channel")).unwrap();
    std::fs::write(
        dir.join(WHEEL_FILE),
        WHEEL.replace("spin.get", "game-spin::Turned"),
    )
    .unwrap();
    let turned = "+++\nid = \"game-spin::Turned\"\nsummary = \"Sent when the wheel turns.\"\n+++\n";
    std::fs::write(dir.join("channel/Turned.md"), turned).unwrap();
    let mut app = App::new();
    app.add_module(HotWheel(dir.display().to_string())).unwrap();
    let e = &get(&mut app, "game-spin::Wheel").unwrap()["entry"];
    assert_eq!(e["fields"][0]["summary"], "How far it has turned.");
    let e = &get(&mut app, "game-spin::Turned").unwrap()["entry"];
    assert_eq!(e["kind"], "channel");
}

/// The docs of `game.nested`: the operation of the module whose docs directory below it is
/// named like a kind with no files of its own.
struct Nested;

impl Module for Nested {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.nested", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        let op = "+++\nid = \"op.nested.check\"\nsummary = \"Check it.\"\n+++\n\n\
                  Know it.\n\n1. Look.\n";
        vec![("crates/game-nested/docs/singleton/check.md", op)]
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[test]
fn only_component_and_channel_directories_hold_reference_files() {
    let mut app = App::new();
    app.add_module(Nested).unwrap();
    let e = &get(&mut app, "op.nested.check").unwrap()["entry"];
    assert_eq!(
        (&e["kind"], &e["goal"]),
        (&json!("operation"), &json!("Know it."))
    );
}

/// A module enabled empty, as a C module is, whose wheel is registered afterwards.
struct Late;

impl Module for Late {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.late", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        let wheel = "+++\nid = \"game-late::Wheel\"\nsummary = \"A late wheel.\"\n+++\n";
        vec![("crates/game-late/docs/component/Wheel.md", wheel)]
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[test]
fn a_component_registered_after_its_module_is_enabled_is_served_with_its_fields() {
    let mut app = App::new();
    app.add_module(Late).unwrap();
    assert!(
        get(&mut app, "game-late::Wheel").is_err(),
        "nothing registered yet"
    );
    app.with_module("game.late", |ctx| {
        ctx.registry()
            .register_dynamic(wheel_desc("game-late::Wheel"))
            .unwrap();
    })
    .unwrap();
    let e = &get(&mut app, "game-late::Wheel").unwrap()["entry"];
    assert_eq!(e["summary"], "A late wheel.");
    assert_eq!(
        e["fields"][0],
        json!({ "name": "angle", "type": "f32", "unit": "rad" })
    );
}

luna_ecs::component! {
    /// Never served: a doc comment is for readers of the code.
    pub struct Gauge {
        pub level: f32,
    }
}

/// A module registering `Gauge`, whose doc comment says something else than its file.
struct Gauged;

impl Module for Gauged {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.gauge", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        let gauge = "+++\nid = \"luna-app::Gauge\"\nsummary = \"How full the tank is.\"\n+++\n";
        vec![("crates/game-gauge/docs/component/Gauge.md", gauge)]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry().register::<Gauge>();
        Ok(())
    }
}

#[test]
fn a_doc_comment_on_a_component_is_not_read_into_its_entry() {
    let mut app = App::new();
    app.add_module(Gauged).unwrap();
    let got = get(&mut app, "luna-app::Gauge").unwrap();
    assert_eq!(got["entry"]["summary"], "How full the tank is.");
    assert_eq!(
        got["entry"]["fields"],
        json!([{ "name": "level", "type": "f32" }])
    );
    assert!(!got.to_string().contains("Never served"), "{got}");
    let described = app.invoke("ecs.component.list", json!({})).unwrap();
    assert!(!described.to_string().contains("Never served"));
}

/// `WHEEL`'s `source`: its view holds its described fields by name.
fn wheel_source() -> String {
    hash(json!({
        "summary": "A wheel that spins.",
        "keywords": ["wheel", "rotor"],
        "details": "The wheel turns about its axle,\n`speed` radians each second.",
        "fields": {
            "angle": "How far it has turned.",
            "speed": "How fast it turns, in radians a second.",
        },
        "examples": {"1": {"title": "read the wheel"}},
    }))
}

/// The table translating `WHEEL` into Chinese but for its `speed` field, made from the English
/// that hashes to `source`.
fn wheel_zh(source: &str) -> String {
    format!(
        "[\"game-spin::Wheel\"]\nsummary = \"一个会转的轮子。\"\nkeywords = [\"轮子\"]\n\
         details = \"轮子绕轴转动，每秒转 `speed` 弧度。\"\n\
         fields.angle = \"已经转过的角度。\"\nexamples.1.title = \"读取轮子\"\n\
         source = \"{source}\"\n"
    )
}

#[test]
fn a_component_translation_in_the_directory_s_table_is_served_in_chinese() {
    let zh = wheel_zh(&wheel_source());
    let mut app = spinning_with(&[(WHEEL_FILE, WHEEL), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game-spin::Wheel", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"], &e["details"]),
        (
            &json!("zh-CN"),
            &json!("一个会转的轮子。"),
            &json!("轮子绕轴转动，每秒转 `speed` 弧度。")
        )
    );
    assert_eq!(e["keywords"], json!(["轮子"]));
    assert_eq!(e["examples"][0]["title"], "读取轮子");
    assert_eq!(e["examples"][0]["code"], "return 1;\n");
    assert_eq!(e["see_also"], json!(["spin.get"]));
    assert!(e.get("stale").is_none(), "{e}");
    let english = &get(&mut app, "game-spin::Wheel").unwrap()["entry"];
    assert_eq!(english["summary"], "A wheel that spins.");
    let found = hits(&mut app, json!({ "query": "轮子", "lang": "zh-CN" }));
    assert_eq!(
        (&found[0]["id"], &found[0]["lang"]),
        (&json!("game-spin::Wheel"), &json!("zh-CN"))
    );
}

#[test]
fn a_field_translation_replaces_that_field_s_description_and_keeps_its_type_and_unit() {
    let zh = wheel_zh(&wheel_source());
    let mut app = spinning_with(&[(WHEEL_FILE, WHEEL), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game-spin::Wheel", "zh-CN").unwrap()["entry"];
    assert_eq!(
        e["fields"],
        json!([
            { "name": "angle", "type": "f32", "unit": "rad", "summary": "已经转过的角度。" },
            { "name": "speed", "type": "f32",
              "summary": "How fast it turns, in radians a second." },
            { "name": "spokes", "type": "u32[4]" },
        ])
    );
}

#[test]
fn a_channel_translation_is_served_like_a_component_s() {
    let turned = "+++\nid = \"game-spin::Turned\"\nsummary = \"Sent when the wheel turns.\"\n+++\n\n\
                  ## Fields\n\n- `angle`: Where it stopped.\n";
    let source = hash(json!({
        "summary": "Sent when the wheel turns.",
        "fields": {"angle": "Where it stopped."},
    }));
    let zh = format!(
        "[\"game-spin::Turned\"]\nsummary = \"轮子转动时发送。\"\nfields.angle = \"停下的位置。\"\n\
         source = \"{source}\"\n"
    );
    let mut app = spinning_with(&[("channel/Turned.md", turned), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game-spin::Turned", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["kind"], &e["lang"], &e["summary"]),
        (
            &json!("channel"),
            &json!("zh-CN"),
            &json!("轮子转动时发送。")
        )
    );
    assert_eq!(
        e["fields"][0],
        json!({ "name": "angle", "type": "f32", "unit": "rad", "summary": "停下的位置。" })
    );
    assert!(e.get("stale").is_none(), "{e}");
}

#[test]
fn a_changed_field_description_makes_its_translation_stale() {
    let zh = wheel_zh(&wheel_source());
    let english = WHEEL.replace("How far it has turned.", "How far it has turned so far.");
    let mut app = spinning_with(&[(WHEEL_FILE, &english), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game-spin::Wheel", "zh-CN").unwrap()["entry"];
    assert_eq!(
        (&e["stale"], &e["fields"][0]["summary"]),
        (&json!(true), &json!("已经转过的角度。"))
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn doc_files_embeds_every_markdown_file_and_table_of_the_docs_directory_and_its_kind_directories() {
    // The core's own docs directory, which this crate's build script lists.
    let files = luna_app::doc_files!("crates/luna-app/docs");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut on_disk = Vec::new();
    for dir in ["", "component/", "channel/"] {
        let listed = std::fs::read_dir(root.join("crates/luna-app/docs").join(dir)).unwrap();
        for name in listed.map(|e| e.unwrap().file_name().into_string().unwrap()) {
            if name.ends_with(".md") || (dir.is_empty() && name.ends_with(".docs.toml")) {
                on_disk.push(format!("crates/luna-app/docs/{dir}{name}"));
            }
        }
    }
    on_disk.sort();
    let mut embedded: Vec<&str> = files.iter().map(|f| f.0).collect();
    embedded.sort();
    assert_eq!(embedded, on_disk);
    for path in [
        "crates/luna-app/docs/find.md",
        "crates/luna-app/docs/zh-CN.docs.toml",
        "crates/luna-app/docs/component/Catalog.md",
        "crates/luna-app/docs/channel/InvokeResult.md",
    ] {
        assert!(embedded.contains(&path), "{path} in {embedded:?}");
    }
    for (path, text) in files {
        assert_eq!(text, std::fs::read_to_string(root.join(path)).unwrap());
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_crate_with_two_modules_embeds_each_docs_directory_apart() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("two-modules");
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("crates/game-two");
    for file in [
        "docs/a.md",
        "docs/zh-CN.docs.toml",
        "docs/two.luna",
        "docs/component/A.md",
        "docs/component/zh-CN.docs.toml",
        "docs/notes/skipped.md",
        "docs/singleton/skipped.md",
        "docs/assets/b.md",
        "docs/assets/fr.docs.toml",
        "docs/assets/channel/B.md",
        "docs/api/game.two.v1/get.md",
        "docs/api/stray.md",
        "docs/host_function/log.md",
        "docs/c_function/luna_app_create.md",
    ] {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), "").unwrap();
    }
    let s = |t: &str| format!("crates/game-two/docs/{t}");
    assert_eq!(
        luna_abi::docs::files(&dir, &["docs", "docs/assets"]),
        [
            (
                "crates/game-two/docs".to_string(),
                vec![
                    s("a.md"),
                    s("api/game.two.v1/get.md"),
                    s("c_function/luna_app_create.md"),
                    s("component/A.md"),
                    s("host_function/log.md"),
                    s("zh-CN.docs.toml")
                ]
            ),
            (
                s("assets"),
                vec![
                    s("assets/b.md"),
                    s("assets/channel/B.md"),
                    s("assets/fr.docs.toml")
                ]
            ),
        ]
    );
    // Another crate's docs directory, as the core lists luna-abi's, keeps its own path.
    let other = root.join("crates/game-abi/docs/c_function");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("x.md"), "").unwrap();
    assert_eq!(
        luna_abi::docs::files(&dir, &["../game-abi/docs"]),
        [(
            "crates/game-abi/docs".to_string(),
            vec!["crates/game-abi/docs/c_function/x.md".to_string()]
        )]
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installing_a_docs_directory_leaves_none_of_an_earlier_install() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("install-docs");
    let _ = std::fs::remove_dir_all(&root);
    let (from, to) = (root.join("from"), root.join("to"));
    std::fs::create_dir_all(from.join("component")).unwrap();
    std::fs::write(from.join("component/Wheel.md"), "now").unwrap();
    std::fs::create_dir_all(to.join("component")).unwrap();
    std::fs::write(to.join("component/Gone.md"), "before").unwrap();
    luna_app::testing::install_docs(&from, &to);
    let text = std::fs::read_to_string(to.join("component/Wheel.md")).unwrap();
    assert_eq!(text, "now");
    assert!(!to.join("component/Gone.md").exists());
}

/// `GET`'s `source`: its view holds its described param, field and status.
fn get_source() -> String {
    hash(json!({
        "summary": "How fast it turns.",
        "details": "Reads the speed.",
        "params": {"target": "What turns."},
        "fields": {"speed": "Turns per second."},
        "errors": {"NOT_FOUND": "`target` turns nothing."},
    }))
}

#[test]
fn an_api_entry_translation_replaces_its_param_result_and_error_descriptions() {
    let zh = format!(
        "[\"game.spin.v1.get\"]\nsummary = \"它转得多快。\"\nparams.target = \"转动的东西。\"\n\
         fields.speed = \"每秒的圈数。\"\nerrors.NOT_FOUND = \"`target` 什么也不转。\"\n\
         source = \"{}\"\n",
        get_source()
    );
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.v1.get", "zh-CN").unwrap()["entry"];
    assert_eq!((&e["lang"], e.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(e["summary"], "它转得多快。");
    assert_eq!(e["details"], "Reads the speed.", "left out: English");
    assert_eq!(
        e["params"],
        json!([{"name": "target", "type": "entity", "summary": "转动的东西。"}])
    );
    assert_eq!(
        e["fields"],
        json!([{"name": "speed", "type": "f32", "summary": "每秒的圈数。"},
               {"name": "turns", "type": "u32"}])
    );
    assert_eq!(
        e["errors"],
        json!([{"status": "NOT_FOUND", "when": "`target` 什么也不转。"},
               {"status": "INVALID"}])
    );
}

/// `spin.get`'s `source`: its view is its descriptor's text.
fn spin_get_source() -> String {
    hash(json!({
        "summary": "Reads how fast the wheel spins.",
        "title": "Get spin",
        "details": "Gives the wheel's `speed`.",
        "params": {"wheel": "The wheel's entity."},
        "examples": {"1": {"title": "the speed now"}},
    }))
}

fn spin_get_zh() -> String {
    format!(
        "[\"spin.get\"]\ntitle = \"读取转速\"\nsummary = \"读取轮子转得多快。\"\n\
         details = \"给出轮子的 `speed`。\"\nparams.wheel = \"轮子的实体。\"\n\
         examples.1.title = \"现在的转速\"\nsource = \"{}\"\n",
        spin_get_source()
    )
}

#[test]
fn a_capability_translation_in_its_module_s_table_covers_its_title_details_params_and_example_titles()
 {
    let zh = spin_get_zh();
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "spin.get", "zh-CN").unwrap()["entry"];
    assert_eq!((&e["lang"], e.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(e["title"], "读取转速");
    assert_eq!(e["summary"], "读取轮子转得多快。");
    assert_eq!(e["details"], "给出轮子的 `speed`。");
    assert_eq!(
        e["params"],
        json!([{"name": "wheel", "type": "integer", "summary": "轮子的实体。"}])
    );
    assert_eq!(e["examples"][0]["title"], "现在的转速");
    assert_eq!(e["examples"][0]["code"], r#"[{"args":{},"id":"spin.get"}]"#);
    let hit = &hits(&mut app, json!({ "query": "转速", "lang": "zh-CN" }))[0];
    assert_eq!(
        (&hit["id"], &hit["title"]),
        (&json!("spin.get"), &json!("读取转速"))
    );
}

#[test]
fn docs_get_serves_a_chinese_capability_entry_with_its_descriptor_in_english() {
    let zh = spin_get_zh();
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let got = get_in(&mut app, "spin.get", "zh-CN").unwrap();
    assert_eq!(got["entry"]["title"], "读取转速");
    let cap = &got["capability"];
    assert_eq!(cap["title"], "Get spin");
    assert_eq!(cap["summary"], "Reads how fast the wheel spins.");
    assert_eq!(cap["description"], "Gives the wheel's `speed`.");
    assert_eq!(
        cap["input_schema"]["properties"]["wheel"]["description"],
        "The wheel's entity."
    );
}

#[test]
fn a_disabled_module_keeps_its_translations() {
    let zh = format!(
        "{}\n{}",
        speed_up_zh(&speed_up_source(), true),
        spin_get_zh()
    );
    let mut app = spinning_with(&[(TABLE, &zh)]);
    app.disable_module("game.spin").unwrap();
    let got = get_in(&mut app, "game.spin.speed_up", "zh-CN").unwrap();
    assert_eq!(
        (
            &got["entry"]["lang"],
            &got["entry"]["summary"],
            &got["enabled"]
        ),
        (&json!("zh-CN"), &json!("让轮子转得更快。"), &json!(false))
    );
    assert_eq!(
        get_in(&mut app, "spin.get", "zh-CN").unwrap()["entry"]["title"],
        "读取转速"
    );
    let hit = &hits(&mut app, json!({ "query": "转速", "lang": "zh-CN" }))[0];
    assert_eq!(
        (&hit["lang"], &hit["enabled"]),
        (&json!("zh-CN"), &json!(false))
    );
}

#[test]
fn a_singleton_s_entry_lists_the_components_and_blobs_it_holds_under_one_summary() {
    let mut app = spinning();
    let e = &get(&mut app, "game.spin").unwrap()["entry"];
    assert_eq!(e["kind"], "singleton");
    assert_eq!(e["summary"], "Singleton of `game.spin`.");
    assert_eq!(
        e["fields"],
        json!([
            {"name": "game-spin::Wheel", "type": "component"},
            {"name": "game-spin::marks", "type": "blob"},
        ])
    );
    assert_eq!(e["see_also"], json!(["game-spin::Wheel"]));
}

#[test]
fn a_capability_s_entry_is_generated_from_its_descriptor() {
    let mut app = spinning();
    let e = &get(&mut app, "spin.get").unwrap()["entry"];
    assert_eq!(e["kind"], "capability");
    assert_eq!(e["title"], "Get spin");
    assert_eq!(e["summary"], "Reads how fast the wheel spins.");
    assert_eq!(e["details"], "Gives the wheel's `speed`.");
    assert_eq!(
        e["params"],
        json!([{"name": "wheel", "type": "integer", "summary": "The wheel's entity."}])
    );
    assert_eq!(e["examples"][0]["lang"], "invoke");
    assert_eq!(e["examples"][0]["title"], "the speed now");
    assert_eq!(e["see_also"], json!(["game.spin.speed_up"]));
    assert_eq!(e["since"], "0.1.0");
}

/// The English view of a served host or C function entry: its text under a translation's keys.
fn function_view(e: &Value) -> Value {
    let mut view = json!({ "summary": e["summary"] });
    if let Some(d) = e.get("details") {
        view["details"] = d.clone();
    }
    let params = e["params"].as_array().unwrap().iter();
    let params =
        params.filter_map(|p| Some((p["name"].as_str()?.to_string(), p.get("summary")?.clone())));
    let params: serde_json::Map<String, Value> = params.collect();
    if !params.is_empty() {
        view["params"] = Value::Object(params);
    }
    let errors = e["errors"].as_array().into_iter().flatten();
    let errors: serde_json::Map<String, Value> = errors
        .map(|x| (x["status"].as_str().unwrap().to_string(), x["when"].clone()))
        .collect();
    if !errors.is_empty() {
        view["errors"] = Value::Object(errors);
    }
    if e["returns"].as_str().unwrap().contains(' ') {
        view["returns"] = e["returns"].clone();
    }
    view
}

/// A core App reading the doc files at these paths under the docs root from `files`.
#[cfg(not(target_arch = "wasm32"))]
fn core_with(name: &str, files: &[(&str, &str)]) -> App {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    let mut app = App::new();
    app.set_docs_root(Some(root));
    app
}

const ABI_TABLE: &str = "crates/luna-abi/docs/zh-CN.docs.toml";

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_c_function_translation_in_luna_abi_s_table_is_served_in_chinese() {
    let english = get(&mut App::new(), "luna_docs_get").unwrap()["entry"].clone();
    let zh = format!(
        "[luna_docs_get]\nsummary = \"把已加载模块的文档条目 `id` 以 JSON 写到 `out`，与 `docs.get` 能力返回的一样。\"\n\
         params.id_len = \"`id` 的字节数。\"\nerrors.NOT_FOUND = \"没有已加载的模块为 `id` 写文档\"\n\
         source = \"{}\"\n",
        hash(function_view(&english))
    );
    let mut app = core_with("abi-table", &[(ABI_TABLE, &zh)]);
    let e = &get_in(&mut app, "luna_docs_get", "zh-CN").unwrap()["entry"];
    assert_eq!((&e["lang"], e.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(
        e["summary"],
        "把已加载模块的文档条目 `id` 以 JSON 写到 `out`，与 `docs.get` 能力返回的一样。"
    );
    assert_eq!(
        e["params"][2],
        json!({"name": "id_len", "type": "size_t", "summary": "`id` 的字节数。"})
    );
    assert_eq!(e["params"][0]["summary"], "The App.", "left out: English");
    assert_eq!(e["errors"][0]["when"], "没有已加载的模块为 `id` 写文档");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_host_function_returns_key_replaces_its_returns_paragraph() {
    let log = "crates/luna-abi/docs/host_function/log.md";
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join(log)).unwrap()
        + "\n## Returns\n\nNothing: the line is written.\n";
    let english = get(&mut core_with("abi-returns-en", &[(log, &text)]), "log").unwrap();
    let english = &english["entry"];
    assert_eq!(english["returns"], "Nothing: the line is written.");
    let zh = format!(
        "[log]\nsummary = \"按 `level` 记录一条 UTF-8 消息（0 错误，1 警告，2 信息，3 调试）。\"\n\
         returns = \"无：这一行已写出。\"\nsource = \"{}\"\n",
        hash(function_view(english))
    );
    let mut app = core_with("abi-returns", &[(log, &text), (ABI_TABLE, &zh)]);
    let e = &get_in(&mut app, "log", "zh-CN").unwrap()["entry"];
    assert_eq!((&e["lang"], e.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(e["returns"], "无：这一行已写出。");
    assert_eq!(e["params"][0]["type"], "uint32_t");
}

/// `fresh` serving, as a packed project does, the Markdown entries and Chinese translations
/// `app` would pack.
fn packed(app: &mut App, mut fresh: App) -> App {
    let entries = app.markdown_entries().into_iter();
    let mut pack: Vec<(String, String)> = entries
        .map(|(m, e)| (m, serde_json::to_string(&e).unwrap()))
        .collect();
    let tables = app.translations("zh-CN").into_iter();
    pack.extend(tables.map(|(m, t)| (format!("{m}.zh-CN"), t.to_string())));
    fresh.set_pack_docs(pack);
    fresh
}

/// The log host function's file with a `## Returns` paragraph, and a Chinese table translating
/// it and `luna_docs_get`.
#[cfg(not(target_arch = "wasm32"))]
fn translated_functions(name: &str, returns: &str) -> App {
    let log = "crates/luna-abi/docs/host_function/log.md";
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text =
        std::fs::read_to_string(root.join(log)).unwrap() + &format!("\n## Returns\n\n{returns}\n");
    let english = get(
        &mut core_with(&format!("{name}-en"), &[(log, &text)]),
        "log",
    )
    .unwrap();
    assert_eq!(english["entry"]["returns"], returns);
    let c = get(&mut App::new(), "luna_docs_get").unwrap()["entry"].clone();
    let zh = format!(
        "[log]\nsummary = \"按 `level` 记录一条消息。\"\nreturns = \"无：这一行已写出。\"\nsource = \"{}\"\n\n\
         [luna_docs_get]\nsummary = \"把文档条目 `id` 以 JSON 写到 `out`，与 `docs.get` 一样。\"\n\
         params.id_len = \"`id` 的字节数。\"\nsource = \"{}\"\n",
        hash(function_view(&english["entry"])),
        hash(function_view(&c))
    );
    core_with(name, &[(log, &text), (ABI_TABLE, &zh)])
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_returns_paragraph_ending_in_a_parenthesis_is_prose() {
    let mut app = translated_functions("abi-returns-paren", "Nothing (the line is written)");
    let e = &get_in(&mut app, "log", "zh-CN").unwrap()["entry"];
    assert_eq!((&e["lang"], e.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(e["returns"], "无：这一行已写出。");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_packed_app_serves_host_and_c_function_entries_and_their_translations() {
    let mut app = translated_functions("abi-packed", "Nothing: the line is written.");
    let mut packed = packed(&mut app, App::new());
    let log = &get_in(&mut packed, "log", "zh-CN").unwrap()["entry"];
    assert_eq!((&log["lang"], log.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(log["returns"], "无：这一行已写出。");
    assert_eq!(log["params"][0]["type"], "uint32_t");
    let c = &get_in(&mut packed, "luna_docs_get", "zh-CN").unwrap()["entry"];
    assert_eq!((&c["lang"], c.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(
        c["summary"],
        "把文档条目 `id` 以 JSON 写到 `out`，与 `docs.get` 一样。"
    );
    assert_eq!(
        c["params"][2],
        json!({"name": "id_len", "type": "size_t", "summary": "`id` 的字节数。"})
    );
    let english = &get(&mut packed, "log").unwrap()["entry"];
    assert_eq!(english["returns"], "Nothing: the line is written.");
}

#[test]
fn a_packed_app_serves_api_entries_and_their_translations() {
    let zh = format!(
        "[\"game.spin.v1.get\"]\nsummary = \"它转得多快。\"\nparams.target = \"转动的东西。\"\n\
         fields.speed = \"每秒的圈数。\"\nerrors.NOT_FOUND = \"`target` 什么也不转。\"\n\
         source = \"{}\"\n",
        get_source()
    );
    let mut fresh = App::new();
    fresh.add_module(Spin(Vec::new())).unwrap();
    let mut packed = packed(&mut spinning_with(&[(TABLE, &zh)]), fresh);
    let e = &get_in(&mut packed, "game.spin.v1.get", "zh-CN").unwrap()["entry"];
    assert_eq!((&e["lang"], e.get("stale")), (&json!("zh-CN"), None));
    assert_eq!(e["summary"], "它转得多快。");
    assert_eq!(
        e["params"],
        json!([{"name": "target", "type": "entity", "summary": "转动的东西。"}])
    );
    assert_eq!(e["errors"][0]["when"], "`target` 什么也不转。");
    let english = &get(&mut packed, "game.spin.v1.get").unwrap()["entry"];
    assert_eq!(english["since"], "1.1");
}

/// The counter module linked in, its embedded files with a Chinese table translating its
/// `counter.spawn` capability in place of the one it ships.
fn linked_counter_with_table() -> App {
    let linked = luna_example_hot_counter::linked();
    let (dir, files) = linked.doc_files[0];
    let table = format!(
        "[\"counter.spawn\"]\nsummary = \"生成一个计数器。\"\nsource = \"{}\"\n",
        "0".repeat(16)
    );
    let mut files = files.to_vec();
    files.retain(|f| !f.0.ends_with(".docs.toml"));
    files.push((format!("{dir}/zh-CN.docs.toml").leak(), table.leak()));
    let doc_files: &'static [_] = vec![(dir, &*files.leak())].leak();
    let mut app = App::new();
    app.add_linked_module(luna_app::LinkedModule {
        doc_files,
        ..linked
    })
    .unwrap();
    app
}

#[test]
fn a_linked_module_translates_its_capabilities_in_the_table_beside_its_embedded_files() {
    let mut app = linked_counter_with_table();
    let e = &get_in(&mut app, "counter.spawn", "zh-CN").unwrap()["entry"];
    assert_eq!(e["lang"], "zh-CN", "{e}");
    assert_eq!(e["summary"], "生成一个计数器。");
    let problems = luna_app::testing::check_docs(linked_counter_with_table, "counter")
        .err()
        .unwrap_or_default();
    assert!(
        !problems.iter().any(|p| p.contains("counter.spawn")),
        "{problems:?}"
    );
}
