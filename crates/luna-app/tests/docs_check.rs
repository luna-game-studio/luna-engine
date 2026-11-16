//! The docs check: every component, channel and API entry a module declares has its doc file,
//! every file names something that exists, and every capability has a summary.

use luna_abi::status;
use luna_app::testing::{DocsReport, check_docs, translatable};
use luna_app::{
    App, CapabilityDesc, DocFile, Effects, Module, ModuleContext, ModuleError, ModuleManifest,
};
use luna_ecs::{ChannelDesc, ComponentDesc, FieldDesc, FieldHint, ScalarKind, Unit};
use serde_json::json;

const TURN: &str = r#"{
  "api": {"name": "game.wheel.v1", "minor": 0},
  "functions": [
    {"name": "turn", "since": 0, "thread": "exclusive", "status": ["OK", "NOT_FOUND"],
     "input": {"name": "game-wheel::Turn", "size": 4, "align": 4,
               "fields": [{"name": "by", "offset": 0, "kind": "f32", "count": 1}]},
     "output": {"name": "game-wheel::Turn", "size": 4, "align": 4,
                "fields": [{"name": "by", "offset": 0, "kind": "f32", "count": 1}]}}
  ]
}"#;

/// The file of the wheel table's entry `turn`.
const TURN_FILE: &str = "crates/game-wheel/docs/api/game.wheel.v1/turn.md";
const COMPLETE: &str = "+++\nid = \"game.wheel.v1.turn\"\nsummary = \"Turns the wheel.\"\nsee_also = [\"wheel.get\"]\n+++\n";

const CHECK: &str = r#"+++
id = "game.wheel.check"
summary = "Check the wheel."
refs = ["wheel.get"]
+++

Know the wheel's angle.

1. Call `wheel.get`.

## Example

```invoke
[{"id": "wheel.get", "args": {}}]
```
"#;

const SLOPPY: &str = "+++\nid = \"game.wheel.v1.turn\"\nsummary = \"Turns the wheel.\"\nsee_also = [\"wheel.gone\"]\n+++\n";

const SLOPPY_CHECK: &str = r#"+++
id = "game.wheel.check"
summary = "Check the wheel."
+++

## Example

```invoke
[{"id": "wheel.get", "args": {"fail": true}}]
```
"#;

/// The wheel component's file, in the wheel module's docs directory.
const WHEEL_FILE: &str = "crates/game-wheel/docs/component/Wheel.md";
const WHEEL_DOC: &str = "+++\nid = \"game-wheel::Wheel\"\nsummary = \"A wheel.\"\n+++\n\n\
                         ## Fields\n\n- `angle`: How far it turned.\n";
/// The file of the channel sent when a wheel turns.
const TURNED_FILE: &str = "crates/game-wheel/docs/channel/Turned.md";
const TURNED_DOC: &str =
    "+++\nid = \"game-wheel::Turned\"\nsummary = \"Sent when a wheel turns.\"\n+++\n";

/// The wheel module with its API entry's file, its operation file, its component's and its
/// channel's files, and more doc files: one at the path of a file it has replaces that file, and
/// one without text leaves it out.
struct Wheel(&'static str, &'static str, Vec<DocFile>);

impl Module for Wheel {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.wheel", "0.1.0").provides_api("game.wheel.v1", 0)
    }
    fn docs(&self) -> Vec<DocFile> {
        let mut files = vec![
            ("crates/game-wheel/docs/check.md", self.1),
            (TURN_FILE, self.0),
            (WHEEL_FILE, WHEEL_DOC),
            (TURNED_FILE, TURNED_DOC),
        ];
        for f in &self.2 {
            files.retain(|g| g.0 != f.0);
            if !f.1.is_empty() {
                files.push(*f);
            }
        }
        files.retain(|f| !f.1.is_empty());
        files
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let angle = FieldDesc {
            name: "angle".into(),
            offset: 0,
            kind: ScalarKind::F32,
            count: 1,
            hint: FieldHint::Unit(Unit::Rad),
        };
        let desc = |name: &str| ComponentDesc {
            name: name.into(),
            size: 4,
            align: 4,
            fields: vec![angle.clone()],
            ..Default::default()
        };
        let registry = ctx.registry();
        registry.register_dynamic(desc("game-wheel::Wheel"))?;
        registry.register_channel(ChannelDesc {
            record: desc("game-wheel::Turned"),
            capacity: 8,
            payload_bytes: 0,
        })?;
        ctx.singleton();
        ctx.provide(
            luna_app::ApiDesc::parse(TURN).map_err(ModuleError::Failed)?,
            |_| status::OK,
        )?;
        ctx.capability(
            CapabilityDesc {
                summary: "Reads the wheel.".into(),
                keywords: KEYWORDS.with(|k| k.borrow().clone()),
                ..CapabilityDesc::new("wheel.get", Effects::ReadOnly)
            },
            |_, args| match args.get("fail") {
                Some(_) => Err(luna_app::CapError::Failed("no wheel".into())),
                None => Ok(json!({ "angle": 0.0 })),
            },
        )
    }
}

thread_local! {
    /// The keywords of `wheel.get`'s descriptor in the wheel modules this thread makes.
    static KEYWORDS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn wheel(docs: &'static str, check: &'static str) -> impl Fn() -> App {
    move || {
        let mut app = App::new();
        app.add_module(Wheel(docs, check, Vec::new())).unwrap();
        app
    }
}

#[test]
fn a_module_whose_docs_cover_what_it_registers_passes_the_docs_check() {
    check_docs(wheel(COMPLETE, CHECK), "game.wheel").unwrap();
}

#[test]
fn the_docs_check_reports_missing_and_unknown_entries() {
    let problems = check_docs(wheel(SLOPPY, SLOPPY_CHECK), "game.wheel").unwrap_err();
    assert_eq!(
        problems,
        [
            "`game.wheel`: entry `game.wheel.check`: an operation needs a goal and steps",
            "`game.wheel`: entry `game.wheel.check`: example 1: `wheel.get` failed: no wheel",
            "`game.wheel`: entry `game.wheel.v1.turn`: see_also `wheel.gone` is no loaded doc \
             entry",
        ]
    );
}

#[test]
fn the_core_s_docs_cover_it() {
    check_docs(App::new, luna_app::CORE).unwrap();
}

const DIAL: &str = "+++\nid = \"game-dial::Dial\"\nsummary = \"Where the dial points.\"\n+++\n\n\
                    ## Example\n\n```eval\nreturn 1;\n```\n\n\
                    ## Example\n\n```eval\nthrow new Error('no dial');\n```\n";

struct Dial;

impl Module for Dial {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.dial", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-dial/docs/component/Dial.md", DIAL)]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry()
            .register_dynamic(luna_ecs::ComponentDesc::opaque("game-dial::Dial", 4, 4))?;
        ctx.capability(
            CapabilityDesc {
                summary: "Reads the dial.".into(),
                ..CapabilityDesc::new("dial.get", Effects::ReadOnly)
            },
            |_, _| Ok(json!(0)),
        )
    }
}

/// Stands in for the script host: an eval fails when its code throws.
struct Evaluator;

impl Module for Evaluator {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.evaluator", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc::new("script.eval", Effects::Destructive),
            |_, args| match args["code"].as_str().unwrap_or("").contains("throw") {
                true => Err(luna_app::CapError::Failed("the code threw".into())),
                false => Ok(json!({ "value": 1 })),
            },
        )
    }
}

#[test]
fn eval_examples_run_through_script_eval_on_a_fresh_app_that_has_it() {
    let with_eval = || {
        let mut app = App::new();
        app.add_module(Evaluator).unwrap();
        app.add_module(Dial).unwrap();
        app
    };
    assert_eq!(
        check_docs(with_eval, "game.dial").unwrap_err(),
        ["`game.dial`: entry `game-dial::Dial`: example 2: `script.eval` failed: the code threw"]
    );
    let without = || {
        let mut app = App::new();
        app.add_module(Dial).unwrap();
        app
    };
    check_docs(without, "game.dial").unwrap();
}

#[test]
fn an_operation_without_steps_fails_check_docs() {
    let goal_only = "+++\nid = \"game.wheel.check\"\nsummary = \"Check the wheel.\"\n+++\n\n\
                     Know the wheel's angle.\n";
    assert_eq!(
        check_docs(wheel(COMPLETE, goal_only), "game.wheel").unwrap_err(),
        ["`game.wheel`: entry `game.wheel.check`: an operation needs a goal and steps"]
    );
}

#[test]
fn invoke_and_eval_examples_in_fences_run_under_check_docs() {
    let examples = format!(
        "{CHECK}\n## Example: a failing call\n\n```invoke\n\
         [{{\"id\": \"wheel.get\", \"args\": {{\"fail\": true}}}}]\n```\n\n\
         ## Example: a throw\n\n```eval\nthrow new Error('no wheel');\n```\n\n\
         ## Example: shown, never run\n\n```ts\nthrow new Error('never run');\n```\n"
    )
    .leak();
    let with_eval = || {
        let mut app = App::new();
        app.add_module(Evaluator).unwrap();
        app.add_module(Wheel(COMPLETE, examples, Vec::new()))
            .unwrap();
        app
    };
    assert_eq!(
        check_docs(with_eval, "game.wheel").unwrap_err(),
        [
            "`game.wheel`: entry `game.wheel.check`: example 2: `wheel.get` failed: no wheel",
            "`game.wheel`: entry `game.wheel.check`: example 3: `script.eval` failed: the code threw",
        ]
    );
}

/// A module with one operation, embedding `files` from docs directory `dir`.
struct Embedding(&'static str, Vec<DocFile>);

impl Module for Embedding {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.embedding", "0.1.0").docs_dir(self.0)
    }
    fn docs(&self) -> Vec<DocFile> {
        self.1.clone()
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

const STEER: &str = "+++\nid = \"game.embedding.steer\"\nsummary = \"Steer.\"\n+++\n\nGo left.\n\n\
                     1. Turn.\n";

#[test]
fn a_static_module_embeds_exactly_the_markdown_files_and_tables_of_its_docs_directory_and_its_kind_directories()
 {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("embedding/docs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let zh = "[\"game.embedding.steer\"]\nsummary = \"转向。\"\nsource = \"0000000000000000\"\n";
    for (file, text) in [
        ("steer.md", STEER),
        ("zh-CN.docs.toml", zh),
        ("forgotten.md", STEER),
        ("component/Lost.md", STEER),
        ("component/zh-CN.docs.toml", zh),
        ("notes/skipped.md", STEER),
        ("api/game.embedding.v1/lost.md", STEER),
        ("embedding.luna", "[docs]\n"),
        ("component/old.luna", "[docs]\n"),
        ("api/game.embedding.v1/old.luna", "[docs]\n"),
        ("api/stray.md", STEER),
    ] {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), text).unwrap();
    }
    let dir: &'static str = dir.to_str().unwrap().to_string().leak();
    let path = |f: &str| -> &'static str { format!("{dir}/{f}").leak() };
    let gone: &'static str = STEER.replace(".steer", ".gone").leak();
    let files = vec![(path("steer.md"), STEER), (path("gone.md"), gone)];
    let embedding = move || {
        let mut app = App::new();
        app.add_module(Embedding(dir, files.clone())).unwrap();
        app
    };
    assert_eq!(
        check_docs(embedding, "game.embedding").unwrap_err(),
        [
            format!("`game.embedding`: doc file `{dir}/gone.md` does not exist"),
            format!(
                "`game.embedding`: doc file {dir}/api/game.embedding.v1/old.luna: a docs \
                 directory holds Markdown files and `<lang>.docs.toml` tables, not this file"
            ),
            format!(
                "`game.embedding`: doc file {dir}/component/old.luna: a docs directory holds \
                 Markdown files and `<lang>.docs.toml` tables, not this file"
            ),
            format!(
                "`game.embedding`: doc file {dir}/embedding.luna: a docs directory holds \
                 Markdown files and `<lang>.docs.toml` tables, not this file"
            ),
            format!(
                "`game.embedding`: doc file {dir}/api/stray.md: an API entry's file is in its \
                 table's directory, api/<table>/stray.md"
            ),
            format!(
                "`game.embedding`: `{dir}/api/game.embedding.v1/lost.md` is in the docs \
                 directory and not embedded"
            ),
            format!(
                "`game.embedding`: `{dir}/component/Lost.md` is in the docs directory and not \
                 embedded"
            ),
            format!(
                "`game.embedding`: `{dir}/forgotten.md` is in the docs directory and not embedded"
            ),
            format!(
                "`game.embedding`: `{dir}/zh-CN.docs.toml` is in the docs directory and not \
                 embedded"
            ),
        ]
    );
}

/// The wheel module with `COMPLETE`, `CHECK` and these files of its docs directory.
fn translated(files: &[(&str, &str)]) -> impl Fn() -> App + 'static {
    let files: Vec<DocFile> = (files.iter())
        .map(|(name, text)| -> DocFile {
            let path = format!("crates/game-wheel/docs/{name}").leak();
            (path, text.to_string().leak())
        })
        .collect();
    move || {
        let mut app = App::new();
        app.add_module(Wheel(COMPLETE, CHECK, files.clone()))
            .unwrap();
        app
    }
}

/// `CHECK`'s `source`: the FNV-1a 64 hash of its English view, which holds no example code.
fn check_source() -> String {
    let view = json!({
        "summary": "Check the wheel.",
        "goal": "Know the wheel's angle.",
        "steps": ["Call `wheel.get`."],
    });
    format!(
        "{:016x}",
        luna_data::json::from_value(&view).unwrap().hash64()
    )
}

/// The wheel's Chinese table, `CHECK`'s entry holding `keys`.
fn check_zh(keys: &str) -> String {
    format!("[\"game.wheel.check\"]\n{keys}")
}

/// A fresh entry's first keys: a summary and the English's hash.
fn fresh() -> String {
    format!(
        "summary = \"检查轮子。\"\nsource = \"{}\"\n",
        check_source()
    )
}

const CHECK_BODY_ZH: &str = "goal = \"知道轮子的角度。\"\nsteps = [\"调用 `wheel.get`。\"]\n";

const TABLE: &str = "zh-CN.docs.toml";
const FILE: &str = "crates/game-wheel/docs/zh-CN.docs.toml";

/// `check_docs`'s problems for the wheel module with this Chinese table.
fn table_problems(table: &str) -> Vec<String> {
    check_docs(translated(&[(TABLE, table)]), "game.wheel").unwrap_err()
}

#[test]
fn a_table_id_naming_no_entry_of_its_directory_fails_naming_the_nearest() {
    let zh = check_zh(&fresh()).replace("game.wheel.check", "game.wheel.chek");
    assert_eq!(
        table_problems(&zh),
        [format!(
            "`game.wheel`: {FILE}:1:2: crates/game-wheel/docs documents no \
             \"game.wheel.chek\"; nearest: game.wheel.check"
        )]
    );
}

#[test]
fn a_key_the_entry_s_kind_does_not_take_fails_naming_its_keys() {
    let keys = format!(
        "{}refs = [\"wheel.get\"]\nexamples.1.code = \"[]\"\n",
        fresh()
    );
    let takes =
        "summary, keywords, details, deprecated, goal, steps, examples.<n>.title and source";
    assert_eq!(
        table_problems(&check_zh(&keys)),
        [
            format!(
                "`game.wheel`: {FILE}:4:1: game.wheel.check is an operation; its translation \
                 takes {takes}, not refs"
            ),
            format!(
                "`game.wheel`: {FILE}:5:12: game.wheel.check is an operation; its translation \
                 takes {takes}, not examples.1.code"
            ),
        ]
    );
}

#[test]
fn a_translation_without_source_fails_naming_the_value_to_write() {
    let zh = check_zh("summary = \"检查轮子。\"\n");
    assert_eq!(
        table_problems(&zh),
        [format!(
            "`game.wheel`: {FILE}:1:2: source is missing; the English hashes to \"{}\"",
            check_source()
        )]
    );
}

#[test]
fn a_translation_without_a_summary_fails() {
    let zh = check_zh(&format!("source = \"{}\"\n", check_source()));
    assert_eq!(
        table_problems(&zh),
        [format!("`game.wheel`: {FILE}:1:2: summary is missing")]
    );
}

#[test]
fn a_table_name_with_a_non_canonical_language_tag_fails() {
    for tag in ["zh-Hans", "zh-cn", "zh_CN", "zh"] {
        let file = format!("{tag}.docs.toml");
        let problems = check_docs(translated(&[(&file, &check_zh(&fresh()))]), "game.wheel");
        assert_eq!(
            problems.unwrap_err(),
            [format!(
                "`game.wheel`: crates/game-wheel/docs/{file}: write the language as zh-CN"
            )]
        );
    }
}

#[test]
fn a_fresh_translation_whose_code_spans_or_links_differ_from_the_english_fails() {
    let body = CHECK_BODY_ZH
        .replace("调用 `wheel.get`。", "调用 `wheel.set`。")
        .replace(
            "知道轮子的角度。",
            "知道轮子的角度（见 [角度](https://example.com/angle)）。",
        );
    assert_eq!(
        table_problems(&check_zh(&(fresh() + &body))),
        [
            format!(
                "`game.wheel`: {FILE}:4:8: the goal has a link to https://example.com/angle, \
                 which its English has not"
            ),
            format!("`game.wheel`: {FILE}:5:10: step 1 lacks the code span wheel.get"),
            format!(
                "`game.wheel`: {FILE}:5:10: step 1 has the code span wheel.set, which its \
                 English has not"
            ),
        ]
    );
}

#[test]
fn a_fresh_translation_with_another_number_of_steps_fails() {
    let body = CHECK_BODY_ZH.replace("。\"]", "。\", \"再调用一次。\"]");
    assert_eq!(
        table_problems(&check_zh(&(fresh() + &body))),
        [format!(
            "`game.wheel`: {FILE}:5:1: 2 steps; its English has 1"
        )]
    );
}

#[test]
fn an_unquoted_dotted_id_fails_naming_the_quoted_header() {
    let zh = check_zh(&fresh()).replace("[\"game.wheel.check\"]", "[game.wheel.check]");
    assert_eq!(
        table_problems(&zh),
        [format!(
            "`game.wheel`: {FILE}:1:2: a doc id is one key: quote it: [\"game.wheel.check\"]"
        )]
    );
}

#[test]
fn an_example_title_key_for_an_example_the_english_lacks_fails() {
    let keys = format!(
        "{}examples.2.title = \"再检查\"\nexamples.1.title = \"检查\"\n",
        fresh()
    );
    assert_eq!(
        table_problems(&check_zh(&keys)),
        [
            format!(
                "`game.wheel`: {FILE}:4:12: game.wheel.check's English has no example 2; it has 1"
            ),
            format!("`game.wheel`: {FILE}:5:12: game.wheel.check's English example 1 has no title"),
        ]
    );
}

#[test]
fn an_empty_value_fails_naming_the_fallback() {
    let keys = format!("{}goal = \"\"\nsteps = []\n", fresh());
    assert_eq!(
        table_problems(&check_zh(&keys)),
        [
            format!(
                "`game.wheel`: {FILE}:4:1: goal is empty; leave a key out to serve its English"
            ),
            format!(
                "`game.wheel`: {FILE}:5:1: steps is empty; leave a key out to serve its English"
            ),
        ]
    );
}

#[test]
fn a_list_holding_an_empty_string_fails() {
    let keys = format!(
        "{}steps = [\"\", \"再调用一次。\"]\nkeywords = [\"\"]\n",
        fresh()
    );
    let why = "holds an empty string, which translates nothing; write it, or leave the key out \
               to serve its English";
    assert_eq!(
        table_problems(&check_zh(&keys)),
        [
            format!("`game.wheel`: {FILE}:4:1: steps {why}"),
            format!("`game.wheel`: {FILE}:5:1: keywords {why}"),
        ]
    );
}

#[test]
fn an_empty_summary_or_source_fails_saying_it_must_be_written() {
    let zh = check_zh("summary = \"\"\nsource = \"\"\n");
    assert_eq!(
        table_problems(&zh),
        [
            format!(
                "`game.wheel`: {FILE}:2:1: summary is empty; write it, since every translation \
                 has one"
            ),
            format!(
                "`game.wheel`: {FILE}:3:1: source is empty; the English hashes to \"{}\"",
                check_source()
            ),
        ]
    );
}

/// An operation in the wheel's docs directory, beside `CHECK`.
const STEER_WHEEL: &str = "+++\nid = \"game.wheel.steer\"\nsummary = \"Steer the wheel.\"\n+++\n\n\
                           Point it left.\n\n1. Turn it.\n";

/// An operation in a directory below the wheel's docs directory.
const TURN_OP: &str = "+++\nid = \"game.wheel.turn\"\nsummary = \"Turn the wheel.\"\n+++\n\n\
                    Turn it once.\n\n1. Turn it.\n";

#[test]
fn a_table_breaking_several_rules_fails_with_each_message_and_serves_english() {
    let steer = format!(
        "{:016x}",
        luna_data::json::from_value(&json!({
            "summary": "Steer the wheel.", "goal": "Point it left.", "steps": ["Turn it."],
        }))
        .unwrap()
        .hash64()
    );
    let long = "很".repeat(161);
    let zh = format!(
        "title = \"轮子\"\n\n\
         [\"game.wheel.check\"]\nsummary = \"{long}\"\nkeywords = 3\ndetails = \"细节。\"\n\
         source = \"{}\"\n\n\
         [\"game.wheel.steer\"]\nsummary = \"转向。\"\nsource = \"ABC\"\n\n\
         [\"game.wheel.turn\"]\nsummary = \"转动。\"\nsource = \"0000000000000000\"\n",
        check_source()
    );
    let files = [
        ("steer.md", STEER_WHEEL),
        ("sub/turn.md", TURN_OP),
        (TABLE, zh.as_str()),
    ];
    let app = translated(&files);
    assert_eq!(
        check_docs(&app, "game.wheel").unwrap_err(),
        [
            format!(
                "`game.wheel`: {FILE}:1:1: a doc id holds its translation's keys: write \
                 [\"title\"]"
            ),
            format!("`game.wheel`: {FILE}:5:1: keywords is a list of strings"),
            format!("`game.wheel`: {FILE}:6:1: game.wheel.check's English has no details"),
            format!("`game.wheel`: {FILE}:4:1: summary is longer than 160 characters"),
            format!(
                "`game.wheel`: {FILE}:11:1: source is 16 lower-case hex digits; the English \
                 hashes to \"{steer}\""
            ),
            format!(
                "`game.wheel`: {FILE}:13:2: crates/game-wheel/docs documents no \
                 \"game.wheel.turn\"; crates/game-wheel/docs/sub does: translate it in its table"
            ),
        ]
    );
    let mut app = app();
    for id in ["game.wheel.check", "game.wheel.steer", "game.wheel.turn"] {
        let got = app.invoke("docs.get", json!({ "id": id, "lang": "zh-CN" }));
        assert_eq!(got.unwrap()["entry"]["lang"], "en", "{id}");
    }
}

#[test]
fn an_id_written_twice_in_a_table_fails_with_both_positions() {
    let zh = check_zh(&fresh()) + "\n" + &check_zh(&fresh());
    assert_eq!(
        table_problems(&zh)[0],
        format!(
            "`game.wheel`: {FILE}:5:2: `\"game.wheel.check\"` is written twice: at 1:2 and 5:2"
        )
    );
}

#[test]
fn an_en_table_fails() {
    let problems = check_docs(
        translated(&[("en.docs.toml", &check_zh(&fresh()))]),
        "game.wheel",
    );
    assert_eq!(
        problems.unwrap_err(),
        [
            "`game.wheel`: crates/game-wheel/docs/en.docs.toml: English has no table; its text \
             is the docs directory's files"
        ]
    );
}

#[test]
fn a_stale_entry_s_key_whose_english_has_no_text_is_neither_served_nor_failed() {
    let keys = "summary = \"检查轮子。\"\nsource = \"0123456789abcdef\"\ndetails = \"细节。\"\n\
                examples.1.title = \"检查\"\nexamples.3.title = \"第三个\"\n";
    let app = translated(&[(TABLE, &check_zh(keys))]);
    let report = check_docs(&app, "game.wheel").unwrap();
    assert_eq!(check_states(&report)[0].2, "stale");
    let got = app()
        .invoke(
            "docs.get",
            json!({ "id": "game.wheel.check", "lang": "zh-CN" }),
        )
        .unwrap();
    let e = &got["entry"];
    assert_eq!(
        (&e["summary"], &e["stale"]),
        (&json!("检查轮子。"), &json!(true))
    );
    assert!(e.get("details").is_none(), "{e}");
    assert!(e["examples"][0].get("title").is_none(), "{e}");
    assert_eq!(e["examples"].as_array().unwrap().len(), 1, "{e}");
}

/// The report's `(lang, id, state, source)`s.
fn states(report: &DocsReport) -> Vec<(String, String, String, String)> {
    states_of(report, |_| true)
}

/// The report's `(lang, id, state, source)`s of the wheel's operation.
fn check_states(report: &DocsReport) -> Vec<(String, String, String, String)> {
    states_of(report, |id| id == "game.wheel.check")
}

fn states_of(
    report: &DocsReport,
    keep: impl Fn(&str) -> bool,
) -> Vec<(String, String, String, String)> {
    (report.translations.iter())
        .filter(|t| keep(&t.id))
        .map(|t| {
            (
                t.lang.clone(),
                t.id.clone(),
                t.state.clone(),
                t.source.clone(),
            )
        })
        .collect()
}

#[test]
fn a_stale_translation_is_reported_and_not_compared() {
    let body = CHECK_BODY_ZH.replace(
        "调用 `wheel.get`。\"",
        "调用 `wheel.read`。\", \"读两次。\"",
    );
    let zh = check_zh(&format!(
        "summary = \"检查轮子。\"\nsource = \"0123456789abcdef\"\n{body}"
    ));
    let report = check_docs(translated(&[(TABLE, &zh)]), "game.wheel").unwrap();
    let s = |t: &str| t.to_string();
    assert_eq!(
        check_states(&report),
        [(
            s("zh-CN"),
            s("game.wheel.check"),
            s("stale"),
            check_source()
        )]
    );
}

#[test]
fn missing_translations_are_reported_per_language_with_their_source() {
    let s = |t: &str| t.to_string();
    let report = check_docs(wheel(COMPLETE, CHECK), "game.wheel").unwrap();
    assert_eq!(
        check_states(&report),
        [(
            s("zh-CN"),
            s("game.wheel.check"),
            s("missing"),
            check_source()
        )]
    );
    assert_eq!(report.translations[0].module, "game.wheel");
    let fr = check_zh("summary = \"Vérifier la roue.\"\nsource = \"0123456789abcdef\"\n");
    let report = check_docs(translated(&[("fr.docs.toml", &fr)]), "game.wheel").unwrap();
    assert_eq!(
        check_states(&report),
        [
            (s("fr"), s("game.wheel.check"), s("stale"), check_source()),
            (
                s("zh-CN"),
                s("game.wheel.check"),
                s("missing"),
                check_source()
            ),
        ]
    );
}

/// The `source`s of the generated entries and the API entry: each view is a summary.
fn singleton_source() -> String {
    hash(json!({ "summary": "Singleton of `game.wheel`." }))
}

fn turn_source() -> String {
    hash(json!({ "summary": "Turns the wheel." }))
}

fn wheel_get_source() -> String {
    hash(json!({ "summary": "Reads the wheel." }))
}

#[test]
fn a_summary_only_translation_is_reported_partial() {
    let s = |t: &str| t.to_string();
    let zh = check_zh(&fresh());
    let report = check_docs(translated(&[(TABLE, &zh)]), "game.wheel").unwrap();
    assert_eq!(
        check_states(&report),
        [(
            s("zh-CN"),
            s("game.wheel.check"),
            s("partial"),
            check_source()
        )]
    );
    let whole = check_zh(&(fresh() + CHECK_BODY_ZH));
    let report = check_docs(translated(&[(TABLE, &whole)]), "game.wheel").unwrap();
    assert_eq!(check_states(&report), [], "a whole translation is neither");
}

#[test]
#[ignore = "run by luna_docs_report_appends_the_report_as_json_lines, with LUNA_DOCS_REPORT set"]
fn the_wheel_s_docs_reported() {
    check_docs(wheel(COMPLETE, CHECK), "game.wheel").unwrap();
}

#[test]
fn luna_docs_report_appends_the_report_as_json_lines() {
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("docs-report.jsonl");
    std::fs::write(&file, "{\"earlier\": true}\n").unwrap();
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_wheel_s_docs_reported",
            "--ignored",
            "--quiet",
        ])
        .env("LUNA_DOCS_REPORT", &file)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stdout)
    );
    let text = std::fs::read_to_string(&file).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            json!({ "earlier": true }),
            json!({ "module": "game.wheel", "lang": "zh-CN", "id": "game-wheel::Turned",
                    "state": "missing", "source": turned_source() }),
            json!({ "module": "game.wheel", "lang": "zh-CN", "id": "game-wheel::Wheel",
                    "state": "missing", "source": wheel_source() }),
            json!({ "module": "game.wheel", "lang": "zh-CN", "id": "game.wheel",
                    "state": "missing", "source": singleton_source() }),
            json!({ "module": "game.wheel", "lang": "zh-CN", "id": "game.wheel.check",
                    "state": "missing", "source": check_source() }),
            json!({ "module": "game.wheel", "lang": "zh-CN", "id": "game.wheel.v1.turn",
                    "state": "missing", "source": turn_source() }),
            json!({ "module": "game.wheel", "lang": "zh-CN", "id": "wheel.get",
                    "state": "missing", "source": wheel_get_source() }),
        ]
    );
}

#[test]
fn chinese_keywords_on_an_english_entry_fail_check_docs() {
    let check = CHECK
        .replace("refs = ", "keywords = [\"wheel\", \"检查\"]\nrefs = ")
        .leak();
    let problems = check_docs(wheel(COMPLETE, check), "game.wheel").unwrap_err();
    assert_eq!(
        problems,
        [
            "`game.wheel`: entry `game.wheel.check`: keyword `检查` is not English; move it to \
             crates/game-wheel/docs/zh-CN.docs.toml"
        ]
    );
}

/// The FNV-1a 64 hash of an English view, as a `source`.
fn hash(view: serde_json::Value) -> String {
    format!(
        "{:016x}",
        luna_data::json::from_value(&view).unwrap().hash64()
    )
}

/// `WHEEL_DOC`'s `source`: its view holds its described field.
fn wheel_source() -> String {
    hash(json!({ "summary": "A wheel.", "fields": {"angle": "How far it turned."} }))
}

fn turned_source() -> String {
    hash(json!({ "summary": "Sent when a wheel turns." }))
}

const WHEEL_NAME: &str = "component/Wheel.md";

/// `check_docs`'s problems for the wheel module with these files of its docs directory.
fn problems_with(files: &[(&str, &str)]) -> Vec<String> {
    check_docs(translated(files), "game.wheel").unwrap_err()
}

/// A wheel file: front matter with `front` after its summary, then `body`.
fn wheel_file(front: &str, body: &str) -> String {
    format!("+++\nid = \"game-wheel::Wheel\"\nsummary = \"A wheel.\"\n{front}+++\n\n{body}")
}

#[test]
fn a_registered_component_without_a_file_fails_naming_the_path_and_its_fields() {
    assert_eq!(
        problems_with(&[(WHEEL_NAME, ""), ("channel/Turned.md", "")]),
        [
            "`game.wheel`: component `game-wheel::Wheel` has no doc: write \
             crates/game-wheel/docs/component/Wheel.md; its fields: angle",
            "`game.wheel`: channel `game-wheel::Turned` has no doc: write \
             crates/game-wheel/docs/channel/Turned.md; its fields: angle",
        ]
    );
}

#[test]
fn a_component_without_field_items_passes() {
    let bare = wheel_file("", "It turns.\n");
    check_docs(translated(&[(WHEEL_NAME, &bare)]), "game.wheel").unwrap();
}

#[test]
fn a_field_item_naming_no_field_fails_naming_the_fields() {
    let file = wheel_file("", "## Fields\n\n- `angel`: How far it turned.\n");
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &file)]),
        [format!(
            "`game.wheel`: doc file {WHEEL_FILE}:8:3: Wheel has no field \"angel\"; its fields: \
             angle"
        )]
    );
}

#[test]
fn a_field_described_twice_fails_with_both_lines() {
    let file = wheel_file(
        "",
        "## Fields\n\n- `angle`: How far it turned.\n- `angle`: In radians.\n",
    );
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &file)]),
        [format!(
            "`game.wheel`: doc file {WHEEL_FILE}:9:3: field \"angle\" is described twice: at \
             8:3 and 9:3"
        )]
    );
}

#[test]
fn a_field_item_of_more_than_one_paragraph_fails_at_its_line() {
    let one = "an item is a single paragraph, without lists, code blocks or more paragraphs";
    for (inside, line) in [
        ("\n  In radians.\n", 10),
        ("  - in radians\n", 9),
        ("\n  ```ts\n  const x = 1;\n  ```\n", 10),
    ] {
        let file = wheel_file(
            "",
            &format!("## Fields\n\n- `angle`: How far it turned.\n{inside}"),
        );
        assert_eq!(
            problems_with(&[(WHEEL_NAME, &file)]),
            [format!(
                "`game.wheel`: doc file {WHEEL_FILE}:{line}:1: the item of `angle` holds more \
                 than its text: {one}"
            )]
        );
    }
}

#[test]
fn a_field_item_without_its_name_or_text_beside_the_list_fails_at_its_line() {
    let unnamed = wheel_file("", "## Fields\n\n- angle: How far it turned.\n");
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &unnamed)]),
        [format!(
            "`game.wheel`: doc file {WHEEL_FILE}:8:1: an item starts with its field's name as a \
             code span and a colon: - `name`: description"
        )]
    );
    let prose = wheel_file(
        "",
        "## Fields\n\nThe fields.\n\n- `angle`: How far it turned.\n",
    );
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &prose)]),
        [format!(
            "`game.wheel`: doc file {WHEEL_FILE}:8:1: a `## Fields` section holds its list and \
             nothing else"
        )]
    );
}

#[test]
fn a_field_item_without_a_description_fails_naming_the_field() {
    let file = wheel_file("", "## Fields\n\n- `angle`:\n");
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &file)]),
        [format!(
            "`game.wheel`: doc file {WHEEL_FILE}:8:1: the item of `angle` describes nothing: \
             write its description, or leave the item out"
        )]
    );
}

#[test]
fn a_file_for_a_component_the_module_does_not_register_fails_naming_the_nearest() {
    let whel = WHEEL_DOC.replace("::Wheel", "::Whel");
    assert_eq!(
        problems_with(&[("component/Whel.md", &whel)]),
        [
            "`game.wheel`: doc file crates/game-wheel/docs/component/Whel.md: no component \
             `game-wheel::Whel` is registered; nearest: game-wheel::Wheel"
        ]
    );
    // A component's file in the channels' directory documents a channel nobody registered.
    assert_eq!(
        problems_with(&[(WHEEL_NAME, ""), ("channel/Wheel.md", WHEEL_DOC)]),
        [
            "`game.wheel`: component `game-wheel::Wheel` has no doc: write \
             crates/game-wheel/docs/component/Wheel.md; its fields: angle",
            "`game.wheel`: doc file crates/game-wheel/docs/channel/Wheel.md: no channel \
             `game-wheel::Wheel` is registered; nearest: game-wheel::Turned",
        ]
    );
}

#[test]
fn a_file_whose_path_is_not_its_id_s_fails_naming_the_path() {
    assert_eq!(
        problems_with(&[(WHEEL_NAME, ""), ("component/Weel.md", WHEEL_DOC)]),
        [
            "`game.wheel`: doc file crates/game-wheel/docs/component/Weel.md: it holds \
             `game-wheel::Wheel`: name it component/Wheel.md"
        ]
    );
}

#[test]
fn a_section_another_kind_takes_fails_naming_the_sections_of_its_kind() {
    for section in ["Params", "Returns", "Errors"] {
        let file = wheel_file(
            "",
            &format!("## {section}\n\n- `angle`: How far it turned.\n"),
        );
        assert_eq!(
            problems_with(&[(WHEEL_NAME, &file)]),
            [format!(
                "`game.wheel`: doc file {WHEEL_FILE}:6:1: a component's file takes `## Fields` \
                 and `## Example: <title>` sections, not `## {section}`"
            )]
        );
    }
}

#[test]
fn an_unknown_front_matter_key_names_the_keys_a_component_file_takes() {
    let file = wheel_file("refs = [\"wheel.get\"]\n", "");
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &file)]),
        [format!(
            "`game.wheel`: doc file {WHEEL_FILE}:4:1: unknown key `refs`; known keys: `id`, \
             `summary`, `keywords`, `see_also`, `since`, `deprecated`"
        )]
    );
}

#[test]
fn a_component_summary_over_160_characters_fails() {
    let file = WHEEL_DOC.replace("A wheel.", &"A wheel. ".repeat(20));
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &file)]),
        ["`game.wheel`: entry `game-wheel::Wheel`: summary is longer than 160 characters"]
    );
}

#[test]
fn an_example_in_a_component_file_runs_under_check_docs() {
    let file = wheel_file(
        "",
        "## Example: read it\n\n```invoke\n[{\"id\": \"wheel.get\", \"args\": {}}]\n```\n\n\
         ## Example: no wheel\n\n```invoke\n\
         [{\"id\": \"wheel.get\", \"args\": {\"fail\": true}}]\n```\n",
    );
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &file)]),
        ["`game.wheel`: entry `game-wheel::Wheel`: example 2: `wheel.get` failed: no wheel"]
    );
}

#[test]
fn a_luna_doc_file_in_a_docs_directory_is_refused() {
    let old = "[docs]\n\n[entry wheel.get kind=capability]\nsummary = \"Reads the wheel.\"\n";
    assert_eq!(
        problems_with(&[("wheel.luna", old)]),
        [
            "`game.wheel`: doc file crates/game-wheel/docs/wheel.luna: a docs directory holds \
             Markdown files and `<lang>.docs.toml` tables, not this file"
        ]
    );
}

#[test]
fn an_api_entry_without_a_file_fails_naming_the_path_and_its_params() {
    assert_eq!(
        problems_with(&[("api/game.wheel.v1/turn.md", "")]),
        [
            "`game.wheel`: api entry `game.wheel.v1.turn` has no doc: write \
             crates/game-wheel/docs/api/game.wheel.v1/turn.md; its params: by"
        ]
    );
}

/// The wheel table's `turn` file with `body` after its front matter.
fn turn_file(body: &str) -> String {
    format!("{COMPLETE}\n{body}")
}

#[test]
fn a_param_item_naming_no_param_fails_naming_the_params() {
    let file = turn_file("## Params\n\n- `bye`: How far.\n");
    assert_eq!(
        problems_with(&[("api/game.wheel.v1/turn.md", &file)]),
        [format!(
            "`game.wheel`: doc file {TURN_FILE}:9:3: turn has no param \"bye\"; its params: by"
        )]
    );
}

#[test]
fn an_errors_item_must_name_a_status_the_entry_declares() {
    let file = turn_file("## Errors\n\n- `NOT_FOUND`: No wheel.\n- `INVALID`: Never.\n");
    assert_eq!(
        problems_with(&[("api/game.wheel.v1/turn.md", &file)]),
        [format!(
            "`game.wheel`: doc file {TURN_FILE}:10:3: turn declares no status \"INVALID\"; it \
             declares NOT_FOUND"
        )]
    );
}

#[test]
fn an_api_file_naming_no_entry_of_a_provided_table_fails_naming_the_nearest() {
    let turm = COMPLETE.replace("v1.turn", "v1.turm");
    assert_eq!(
        problems_with(&[("api/game.wheel.v1/turm.md", &turm)]),
        [
            "`game.wheel`: doc file crates/game-wheel/docs/api/game.wheel.v1/turm.md: no api \
             entry `game.wheel.v1.turm` is provided; nearest: game.wheel.v1.turn"
        ]
    );
}

#[test]
fn chinese_keywords_in_a_capability_descriptor_fail_check_docs() {
    KEYWORDS.with(|k| *k.borrow_mut() = vec!["wheel".into(), "轮子".into()]);
    let problems = check_docs(wheel(COMPLETE, CHECK), "game.wheel").unwrap_err();
    KEYWORDS.with(|k| k.borrow_mut().clear());
    assert_eq!(
        problems,
        [
            "`game.wheel`: entry `wheel.get`: keyword `轮子` is not English; move it to \
             crates/game-wheel/docs/zh-CN.docs.toml"
        ]
    );
}

#[test]
fn a_capability_without_a_summary_fails_check_docs() {
    let bare = || {
        let mut app = App::new();
        app.add_module(Wheel(COMPLETE, CHECK, Vec::new())).unwrap();
        app.with_module("game.wheel", |ctx| {
            let desc = CapabilityDesc::new("wheel.spin", Effects::Mutating);
            ctx.capability(desc, |_, _| Ok(json!({})))
        })
        .unwrap()
        .unwrap();
        app
    };
    assert_eq!(
        check_docs(bare, "game.wheel").unwrap_err(),
        ["`game.wheel`: capability `wheel.spin` has no summary"]
    );
}

#[test]
fn a_table_id_naming_no_capability_of_the_module_fails_naming_the_nearest() {
    let zh = format!("[\"wheel.gte\"]\n{}", fresh());
    assert_eq!(
        table_problems(&zh),
        [format!(
            "`game.wheel`: {FILE}:1:2: crates/game-wheel/docs documents no \"wheel.gte\"; \
             nearest: wheel.get"
        )]
    );
}

#[test]
fn a_title_key_on_an_entry_that_is_not_a_capability_fails() {
    let keys = format!("{}title = \"检查\"\n", fresh());
    let takes =
        "summary, keywords, details, deprecated, goal, steps, examples.<n>.title and source";
    assert_eq!(
        table_problems(&check_zh(&keys)),
        [format!(
            "`game.wheel`: {FILE}:4:1: game.wheel.check is an operation; its translation takes \
             {takes}, not title"
        )]
    );
}

#[test]
fn a_deprecated_key_on_an_entry_that_is_not_deprecated_fails() {
    let keys = format!("{}deprecated = \"别用了。\"\n", fresh());
    assert_eq!(
        table_problems(&check_zh(&keys)),
        [format!(
            "`game.wheel`: {FILE}:4:1: game.wheel.check's English is not deprecated"
        )]
    );
}

#[test]
fn a_core_capability_translated_outside_luna_app_s_table_fails_naming_that_table() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("docs-root-core-cap");
    let dir = root.join("crates/luna-abi/docs");
    std::fs::create_dir_all(&dir).unwrap();
    let zh = "[\"module.list\"]\nsummary = \"列出模块。\"\nsource = \"0000000000000000\"\n";
    std::fs::write(dir.join(TABLE), zh).unwrap();
    let app = move || {
        let mut app = App::new();
        app.set_docs_root(Some(root.clone()));
        app
    };
    assert_eq!(
        check_docs(app, luna_app::CORE).unwrap_err(),
        [
            "`luna.core`: crates/luna-abi/docs/zh-CN.docs.toml:1:2: crates/luna-abi/docs \
             documents no \"module.list\"; crates/luna-app/docs does: translate it in its table"
        ]
    );
}

/// The wheel's Chinese table holding the wheel component's entry with `keys`.
fn wheel_zh(keys: &str) -> String {
    format!("[\"game-wheel::Wheel\"]\n{keys}")
}

/// A fresh wheel entry's first keys: a summary and the English's hash.
fn fresh_wheel() -> String {
    format!("summary = \"轮子。\"\nsource = \"{}\"\n", wheel_source())
}

#[test]
fn a_component_id_in_another_docs_directory_s_table_fails_naming_the_table_that_takes_it() {
    // The core documents the Registry's own components in `crates/luna-ecs/docs`.
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("docs-root-other-table");
    let dir = root.join("crates/luna-app/docs");
    std::fs::create_dir_all(&dir).unwrap();
    let zh = "[\"luna-ecs::Time\"]\nsummary = \"帧时钟。\"\nsource = \"0000000000000000\"\n";
    std::fs::write(dir.join(TABLE), zh).unwrap();
    let app = move || {
        let mut app = App::new();
        app.set_docs_root(Some(root.clone()));
        app
    };
    assert_eq!(
        check_docs(app, luna_app::CORE).unwrap_err(),
        [
            "`luna.core`: crates/luna-app/docs/zh-CN.docs.toml:1:2: crates/luna-app/docs \
             documents no \"luna-ecs::Time\"; crates/luna-ecs/docs does: translate it in its table"
        ]
    );
}

#[test]
fn goal_or_steps_on_a_component_fails_naming_the_keys_a_component_takes() {
    let keys = format!("{}goal = \"目标。\"\nsteps = [\"一步。\"]\n", fresh_wheel());
    let takes =
        "summary, keywords, details, deprecated, fields.<name>, examples.<n>.title and source";
    assert_eq!(
        table_problems(&wheel_zh(&keys)),
        [
            format!(
                "`game.wheel`: {FILE}:4:1: game-wheel::Wheel is a component; its translation \
                 takes {takes}, not goal"
            ),
            format!(
                "`game.wheel`: {FILE}:5:1: game-wheel::Wheel is a component; its translation \
                 takes {takes}, not steps"
            ),
        ]
    );
}

#[test]
fn a_field_key_its_english_does_not_describe_fails_naming_the_described_fields() {
    let keys = format!("{}fields.angel = \"转过的角度。\"\n", fresh_wheel());
    assert_eq!(
        table_problems(&wheel_zh(&keys)),
        [format!(
            "`game.wheel`: {FILE}:4:8: Wheel's English describes no field \"angel\"; it \
             describes angle"
        )]
    );
    let turned = format!(
        "[\"game-wheel::Turned\"]\nsummary = \"转动时发送。\"\nsource = \"{}\"\n\
         fields.angle = \"角度。\"\n",
        turned_source()
    );
    assert_eq!(
        table_problems(&turned),
        [format!(
            "`game.wheel`: {FILE}:4:8: Turned's English describes no field \"angle\"; it \
             describes none"
        )]
    );
}

#[test]
fn a_fresh_field_translation_whose_code_spans_differ_fails() {
    let english = WHEEL_DOC.replace("How far it turned.", "How far it turned, in `rad`.");
    let source = hash(json!({
        "summary": "A wheel.",
        "fields": {"angle": "How far it turned, in `rad`."},
    }));
    let zh = wheel_zh(&format!(
        "summary = \"轮子。\"\nsource = \"{source}\"\nfields.angle = \"转过的角度，单位 `deg`。\"\n"
    ));
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &english), (TABLE, &zh)]),
        [
            format!("`game.wheel`: {FILE}:4:16: field angle lacks the code span rad"),
            format!(
                "`game.wheel`: {FILE}:4:16: field angle has the code span deg, which its \
                 English has not"
            ),
        ]
    );
}

#[test]
fn a_summary_only_component_translation_is_reported_partial() {
    let s = |t: &str| t.to_string();
    let wheel = |report: &DocsReport| states_of(report, |id| id == "game-wheel::Wheel");
    let zh = wheel_zh(&fresh_wheel());
    let report = check_docs(translated(&[(TABLE, &zh)]), "game.wheel").unwrap();
    assert_eq!(
        wheel(&report),
        [(
            s("zh-CN"),
            s("game-wheel::Wheel"),
            s("partial"),
            wheel_source()
        )]
    );
    let whole = wheel_zh(&(fresh_wheel() + "fields.angle = \"转过的角度。\"\n"));
    let report = check_docs(translated(&[(TABLE, &whole)]), "game.wheel").unwrap();
    assert_eq!(wheel(&report), [], "a whole translation is neither");
}

#[test]
fn missing_translations_of_every_kind_are_reported_with_their_source() {
    let s = |t: &str| t.to_string();
    let report = check_docs(wheel(COMPLETE, CHECK), "game.wheel").unwrap();
    assert_eq!(
        states(&report),
        [
            (
                s("zh-CN"),
                s("game-wheel::Turned"),
                s("missing"),
                turned_source()
            ),
            (
                s("zh-CN"),
                s("game-wheel::Wheel"),
                s("missing"),
                wheel_source()
            ),
            (
                s("zh-CN"),
                s("game.wheel"),
                s("missing"),
                singleton_source()
            ),
            (
                s("zh-CN"),
                s("game.wheel.check"),
                s("missing"),
                check_source()
            ),
            (
                s("zh-CN"),
                s("game.wheel.v1.turn"),
                s("missing"),
                turn_source()
            ),
            (s("zh-CN"), s("wheel.get"), s("missing"), wheel_get_source()),
        ]
    );
}

#[test]
fn every_translatable_entry_is_listed_with_its_table_s_directory_and_the_english_it_translates() {
    let mut app = wheel(COMPLETE, CHECK)();
    let listed = translatable(&mut app, "game.wheel");
    let ids: Vec<(&str, &str)> = (listed.iter())
        .map(|(dir, id, _)| (dir.as_str(), id.as_str()))
        .collect();
    let dir = "crates/game-wheel/docs";
    assert_eq!(
        ids,
        [
            (dir, "game-wheel::Turned"),
            (dir, "game-wheel::Wheel"),
            (dir, "game.wheel"),
            (dir, "game.wheel.check"),
            (dir, "game.wheel.v1.turn"),
            (dir, "wheel.get"),
        ]
    );
    let check = listed.iter().find(|(_, id, _)| id == "game.wheel.check");
    assert_eq!(
        check.unwrap().2,
        json!({
            "summary": "Check the wheel.",
            "goal": "Know the wheel's angle.",
            "steps": ["Call `wheel.get`."],
            "source": check_source(),
        })
    );
}

#[test]
fn chinese_keywords_in_an_english_component_file_fail_naming_the_table() {
    let file = WHEEL_DOC.replace("+++\n\n", "keywords = [\"wheel\", \"轮子\"]\n+++\n\n");
    assert_eq!(
        problems_with(&[(WHEEL_NAME, &file)]),
        [
            "`game.wheel`: entry `game-wheel::Wheel`: keyword `轮子` is not English; move it to \
             crates/game-wheel/docs/zh-CN.docs.toml"
        ]
    );
}
