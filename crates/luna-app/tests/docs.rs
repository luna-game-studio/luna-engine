use luna_app::{
    App, CapError, CapabilityDesc, DocEntry, DocExample, DocFile, Effects, Module, ModuleContext,
    ModuleError, ModuleManifest, parse_operation,
};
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

const SPIN_DOCS: &str = r#"
[docs]

[entry spin.get kind=capability]
summary = "Reads how fast the wheel spins."
since = "0.1.0"
see_also = [game.spin.speed_up]
"#;

/// The spin module, with doc files beyond its reference entries and its operation.
struct Spin(Vec<DocFile>);

impl Module for Spin {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            docs: Some("crates/game-spin/docs".into()),
            ..ModuleManifest::new("game.spin", "0.2.0")
        }
    }
    fn docs(&self) -> Vec<DocFile> {
        let mut files = vec![
            ("crates/game-spin/docs/spin.luna", SPIN_DOCS),
            ("crates/game-spin/docs/speed_up.md", SPEED_UP),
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
[docs]

[entry dial.turn.set kind=capability]
summary = "Turns the dial: sets the dial's turn."

[entry game-dial::Dial kind=component]
summary = "Where a dial points; set it to turn the dial."

[example lang=eval]
code = "return 1;"
"#;

struct Dial;

impl Module for Dial {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.dial", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-dial/docs/dial.luna", DIAL_DOCS)]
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
    std::fs::write(dir.join("spin.luna"), edited).unwrap();

    let mut app = spinning();
    app.set_docs_root(Some(root));
    let got = get(&mut app, "spin.get").unwrap();
    assert_eq!(got["entry"]["summary"], "Tells how fast the wheel spins.");

    app.set_docs_root(None);
    let got = get(&mut app, "spin.get").unwrap();
    assert_eq!(got["entry"]["summary"], "Reads how fast the wheel spins.");
}

#[test]
fn an_operation_in_a_luna_doc_file_is_refused_naming_the_markdown_form() {
    let old = "[docs]\n\n[entry op.x kind=operation]\nsummary = \"X.\"\ngoal = \"X.\"\n";
    let e = luna_app::parse_doc_file(old).unwrap_err();
    assert!(e.contains("docs/<name>.md"), "{e}");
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
const TABLE: &str = "zh-Hans.docs.toml";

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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
    assert_eq!(e["lang"], "zh-Hans");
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
        json!({ "query": "wheel faster", "lang": "zh-Hans" }),
    );
    let hit = found
        .iter()
        .find(|h| h["id"] == "game.spin.speed_up")
        .unwrap();
    assert_eq!(
        (&hit["summary"], &hit["lang"]),
        (&json!("让轮子转得更快。"), &json!("zh-Hans"))
    );
}

#[test]
fn an_entry_without_a_translation_is_served_in_english_with_lang_en() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    let e = &get_in(&mut app, "spin.get", "zh-Hans").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("en"), &json!("Reads how fast the wheel spins."))
    );
    let e = &get(&mut app, "game.spin.speed_up").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("en"), &json!("Make the wheel spin faster."))
    );
    let found = hits(
        &mut app,
        json!({ "query": "wheel spins", "lang": "zh-Hans" }),
    );
    let hit = found.iter().find(|h| h["id"] == "spin.get").unwrap();
    assert_eq!(hit["lang"], "en");
}

#[test]
fn a_summary_only_translation_serves_the_english_goal_steps_and_details() {
    let english = format!("{SPEED_UP}\nThe wheel has no brake.\n");
    let zh = speed_up_zh(&speed_up_source(), false);
    let mut app = spinning_with(&[("speed_up.md", &english), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("zh-Hans"), &json!("让轮子转得更快。"))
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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
    assert_eq!(e["goal"], "轮子转速提高到两倍。\n\n它没有刹车。");
}

#[test]
fn a_changed_example_s_code_leaves_its_translation_fresh_and_serves_the_new_code() {
    let english = SPEED_UP.replace("\"args\": {}", "\"args\": {\"x\": 1}");
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[("speed_up.md", &english), (TABLE, &zh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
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
    let e = &get_in(&mut app, "game.spin.slow_down", "zh-Hans").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["summary"]),
        (&json!("en"), &json!("Make the wheel spin slower."))
    );
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
    assert_eq!(
        (&e["lang"], &e["goal"]),
        (&json!("zh-Hans"), &json!("轮子转速提高到两倍。"))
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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
    assert_eq!(e["summary"], "让轮子转得更快些。");
}

#[test]
fn a_markdown_file_named_with_a_language_tag_is_read_as_an_operation() {
    let mut app = spinning_with(&[("slow_down.zh-Hans.md", SLOW_DOWN)]);
    let e = &get_in(&mut app, "game.spin.slow_down", "zh-Hans").unwrap()["entry"];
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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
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
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
    assert_eq!(
        (&e["summary"], &e["stale"]),
        (&json!("让轮子转得更快。"), &json!(true))
    );
    let found = hits(&mut app, json!({ "query": "转速", "lang": "zh-Hans" }));
    assert_eq!(
        (&found[0]["id"], &found[0]["stale"]),
        (&json!("game.spin.speed_up"), &json!(true))
    );
    let fresh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &fresh)]);
    let e = &get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap()["entry"];
    assert!(e.get("stale").is_none(), "{e}");
}

#[test]
fn lang_resolves_through_the_cldr_fallback() {
    let zh = speed_up_zh(&speed_up_source(), true);
    let mut app = spinning_with(&[(TABLE, &zh)]);
    for (asked, served) in [
        ("zh", "zh-Hans"),
        ("zh-CN", "zh-Hans"),
        ("zh-SG", "zh-Hans"),
        ("zh-Hans-TW", "zh-Hans"),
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
    let chinese = hits(&mut app, json!({ "query": "加速", "lang": "zh-Hans" }));
    assert_eq!(
        (&chinese[0]["lang"], &chinese[0]["summary"]),
        (&json!("zh-Hans"), &json!("让轮子转得更快。"))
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
    assert_eq!(listing, ["game.spin.speed_up", "spin.get"]);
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
    let got = get_in(&mut app, "game.spin.slow_down", "zh-Hans").unwrap();
    assert_eq!(got["entry"]["lang"], "en", "no translation of its own");
    assert_eq!(
        (&got["refs"][0]["lang"], &got["refs"][0]["summary"]),
        (&json!("zh-Hans"), &json!("让轮子转得更快。"))
    );
    assert_eq!(got["refs"][1]["lang"], "en");
    let cap = get_in(&mut app, "spin.get", "zh-Hans").unwrap();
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
        ("john.smith\\zh-Hans.docs.toml", zh),
    ]);
    let got = get_in(&mut app, "game.spin.slow_down", "zh-Hans").unwrap();
    assert_eq!(
        (&got["entry"]["lang"], &got["entry"]["summary"]),
        (&json!("zh-Hans"), &json!("让轮子转得更慢。"))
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
            ("crates/game-rival/docs/zh-Hans.docs.toml", self.0),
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
    let found = hits(&mut app, json!({ "query": "faster", "lang": "zh-Hans" }));
    let hit = found.iter().find(|h| h["id"] == "game.spin.speed_up");
    let english = (&json!("en"), &json!("Make the wheel spin faster."));
    assert_eq!(hit.map(|h| (&h["lang"], &h["summary"])), Some(english));
    let got = get_in(&mut app, "game.spin.speed_up", "zh-Hans").unwrap();
    assert_eq!((&got["entry"]["lang"], &got["entry"]["summary"]), english);
}
