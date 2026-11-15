//! The docs check: every capability, component, channel, singleton and API entry a module
//! registers has a doc entry, and every entry names something that exists.

use luna_abi::status;
use luna_app::testing::{DocsReport, check_docs};
use luna_app::{
    App, CapabilityDesc, DocFile, Effects, Module, ModuleContext, ModuleError, ModuleManifest,
};
use luna_ecs::{ChannelDesc, ComponentDesc, FieldDesc, FieldHint, ScalarKind, Unit};
use serde_json::json;

const TURN: &str = r#"{
  "api": {"name": "game.wheel.v1", "minor": 0},
  "functions": [
    {"name": "turn", "since": 0, "thread": "exclusive",
     "input": {"name": "game-wheel::Turn", "size": 4, "align": 4,
               "fields": [{"name": "by", "offset": 0, "kind": "f32", "count": 1}]},
     "output": {"name": "game-wheel::Turn", "size": 4, "align": 4,
                "fields": [{"name": "by", "offset": 0, "kind": "f32", "count": 1}]}}
  ]
}"#;

const COMPLETE: &str = r#"
[docs]

[entry wheel.get kind=capability]
summary = "Reads the wheel."
errors = [{status = NOT_FOUND, when = "there is no wheel"}]

[entry game-wheel::Wheel kind=component]
summary = "A wheel."
fields = [{name = angle, type = f32, unit = "rad", summary = "How far it turned."}]

[entry game-wheel::Turned kind=channel]
summary = "Sent when a wheel turns."

[entry game.wheel kind=singleton]
summary = "The wheel module's settings."

[entry game.wheel.v1.turn kind=api]
summary = "Turns the wheel."
see_also = [wheel.get]
"#;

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

const SLOPPY: &str = r#"
[docs]

[entry wheel.get kind=capability]
summary = "Reads the wheel."
errors = [{status = MISSING, when = "never"}]
see_also = [wheel.gone]

[entry wheel.set kind=capability]
summary = "Sets the wheel."
"#;

const SLOPPY_CHECK: &str = r#"+++
id = "game.wheel.check"
summary = "Check the wheel."
+++

## Example

```invoke
[{"id": "wheel.get", "args": {"fail": true}}]
```
"#;

/// The wheel module with its reference entries, its operation file and more doc files.
struct Wheel(&'static str, &'static str, Vec<DocFile>);

impl Module for Wheel {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.wheel", "0.1.0").provides_api("game.wheel.v1", 0)
    }
    fn docs(&self) -> Vec<DocFile> {
        let mut files = vec![
            ("crates/game-wheel/docs/wheel.luna", self.0),
            ("crates/game-wheel/docs/check.md", self.1),
        ];
        files.extend(self.2.iter().copied());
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
        ctx.provide_api(TURN, |_| status::OK)?;
        ctx.capability(
            CapabilityDesc {
                summary: "Reads the wheel.".into(),
                ..CapabilityDesc::new("wheel.get", Effects::ReadOnly)
            },
            |_, args| match args.get("fail") {
                Some(_) => Err(luna_app::CapError::Failed("no wheel".into())),
                None => Ok(json!({ "angle": 0.0 })),
            },
        )
    }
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
fn check_docs_reports_a_unit_that_disagrees_with_the_hint() {
    let docs = COMPLETE.replace(r#"unit = "rad""#, r#"unit = "deg""#);
    let problems = check_docs(wheel(docs.leak(), CHECK), "game.wheel").unwrap_err();
    assert_eq!(
        problems,
        [
            "`game.wheel`: entry `game-wheel::Wheel`: field `angle` has unit `deg`, its descriptor `rad`"
        ]
    );
}

#[test]
fn the_docs_check_reports_missing_and_unknown_entries() {
    let problems = check_docs(wheel(SLOPPY, SLOPPY_CHECK), "game.wheel").unwrap_err();
    assert_eq!(
        problems,
        [
            "`game.wheel`: component `game-wheel::Wheel` has no doc entry",
            "`game.wheel`: channel `game-wheel::Turned` has no doc entry",
            "`game.wheel`: singleton `game.wheel` has no doc entry",
            "`game.wheel`: api `game.wheel.v1.turn` has no doc entry",
            "`game.wheel`: entry `wheel.get`: `MISSING` is not a status",
            "`game.wheel`: entry `wheel.get`: see_also `wheel.gone` is no loaded doc entry",
            "`game.wheel`: entry `wheel.set`: no capability `wheel.set` is registered by the module",
            "`game.wheel`: entry `game.wheel.check`: an operation needs a goal and steps",
            "`game.wheel`: entry `game.wheel.check`: example 1: `wheel.get` failed: no wheel",
        ]
    );
}

#[test]
fn the_core_s_docs_cover_it() {
    check_docs(App::new, luna_app::CORE).unwrap();
}

const DIAL: &str = r#"
[docs]

[entry dial.get kind=capability]
summary = "Reads the dial."

[example lang=eval]
code = "return 1;"

[example lang=eval]
code = "throw new Error('no dial');"
"#;

struct Dial;

impl Module for Dial {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.dial", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-dial/docs/dial.luna", DIAL)]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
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
        ["`game.dial`: entry `dial.get`: example 2: `script.eval` failed: the code threw"]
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
fn a_static_module_embeds_exactly_the_markdown_files_and_tables_of_its_docs_directory() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("embedding/docs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let zh = "[\"game.embedding.steer\"]\nsummary = \"转向。\"\nsource = \"0000000000000000\"\n";
    for (file, text) in [
        ("steer.md", STEER),
        ("zh-Hans.docs.toml", zh),
        ("forgotten.md", STEER),
    ] {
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
                "`game.embedding`: `{dir}/forgotten.md` is in the docs directory and not embedded"
            ),
            format!(
                "`game.embedding`: `{dir}/zh-Hans.docs.toml` is in the docs directory and not \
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

const TABLE: &str = "zh-Hans.docs.toml";
const FILE: &str = "crates/game-wheel/docs/zh-Hans.docs.toml";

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
    let takes = "summary, keywords, details, goal, steps, examples.<n>.title and source";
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
    for tag in ["zh-hans", "zh_CN", "zh"] {
        let file = format!("{tag}.docs.toml");
        let problems = check_docs(translated(&[(&file, &check_zh(&fresh()))]), "game.wheel");
        assert_eq!(
            problems.unwrap_err(),
            [format!(
                "`game.wheel`: crates/game-wheel/docs/{file}: write the language as zh-Hans"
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
        let got = app.invoke("docs.get", json!({ "id": id, "lang": "zh-Hans" }));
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
    assert_eq!(report.translations[0].state, "stale");
    let got = app()
        .invoke(
            "docs.get",
            json!({ "id": "game.wheel.check", "lang": "zh-Hans" }),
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
    (report.translations.iter())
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
        states(&report),
        [(
            s("zh-Hans"),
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
        states(&report),
        [(
            s("zh-Hans"),
            s("game.wheel.check"),
            s("missing"),
            check_source()
        )]
    );
    assert_eq!(report.translations[0].module, "game.wheel");
    let fr = check_zh("summary = \"Vérifier la roue.\"\nsource = \"0123456789abcdef\"\n");
    let report = check_docs(translated(&[("fr.docs.toml", &fr)]), "game.wheel").unwrap();
    assert_eq!(
        states(&report),
        [
            (s("fr"), s("game.wheel.check"), s("stale"), check_source()),
            (
                s("zh-Hans"),
                s("game.wheel.check"),
                s("missing"),
                check_source()
            ),
        ]
    );
}

#[test]
fn a_summary_only_translation_is_reported_partial() {
    let s = |t: &str| t.to_string();
    let zh = check_zh(&fresh());
    let report = check_docs(translated(&[(TABLE, &zh)]), "game.wheel").unwrap();
    assert_eq!(
        states(&report),
        [(
            s("zh-Hans"),
            s("game.wheel.check"),
            s("partial"),
            check_source()
        )]
    );
    let whole = check_zh(&(fresh() + CHECK_BODY_ZH));
    let report = check_docs(translated(&[(TABLE, &whole)]), "game.wheel").unwrap();
    assert_eq!(states(&report), [], "a whole translation is neither");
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
            json!({ "module": "game.wheel", "lang": "zh-Hans", "id": "game.wheel.check",
                    "state": "missing", "source": check_source() }),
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
             crates/game-wheel/docs/zh-Hans.docs.toml"
        ]
    );
}
