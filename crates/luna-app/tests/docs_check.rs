//! The docs check: every capability, component, channel, singleton and API entry a module
//! registers has a doc entry, and every entry names something that exists.

use luna_abi::status;
use luna_app::testing::check_docs;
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
[[entry]]
id = "wheel.get"
kind = "capability"
summary = "Reads the wheel."
errors = [{ status = "NOT_FOUND", when = "there is no wheel" }]

[[entry]]
id = "game-wheel::Wheel"
kind = "component"
summary = "A wheel."
fields = [{ name = "angle", type = "f32", unit = "rad", summary = "How far it turned." }]

[[entry]]
id = "game-wheel::Turned"
kind = "channel"
summary = "Sent when a wheel turns."

[[entry]]
id = "game.wheel"
kind = "singleton"
summary = "The wheel module's settings."

[[entry]]
id = "game.wheel.v1.turn"
kind = "api"
summary = "Turns the wheel."
see_also = ["wheel.get"]

[[entry]]
id = "game.wheel.check"
kind = "operation"
summary = "Check the wheel."
goal = "Know the wheel's angle."
steps = ["Call `wheel.get`."]
refs = ["wheel.get"]

[[entry.examples]]
lang = "invoke"
code = '[{"id": "wheel.get", "args": {}}]'
"#;

const SLOPPY: &str = r#"
[[entry]]
id = "wheel.get"
kind = "capability"
summary = "Reads the wheel."
errors = [{ status = "MISSING", when = "never" }]
see_also = ["wheel.gone"]

[[entry]]
id = "wheel.set"
kind = "capability"
summary = "Sets the wheel."

[[entry]]
id = "game.wheel.check"
kind = "operation"
summary = "Check the wheel."

[[entry.examples]]
lang = "invoke"
code = '[{"id": "wheel.get", "args": {"fail": true}}]'
"#;

struct Wheel(&'static str);

impl Module for Wheel {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.wheel", "0.1.0").provides_api("game.wheel.v1", 0)
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-wheel/docs/wheel.toml", self.0)]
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
        let world = ctx.world();
        world.register_dynamic(desc("game-wheel::Wheel"))?;
        world.register_channel(ChannelDesc {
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

fn wheel(docs: &'static str) -> impl Fn() -> App {
    move || {
        let mut app = App::new();
        app.add_module(Wheel(docs)).unwrap();
        app
    }
}

#[test]
fn a_module_whose_docs_cover_what_it_registers_passes_the_docs_check() {
    check_docs(wheel(COMPLETE), "game.wheel").unwrap();
}

#[test]
fn check_docs_reports_a_unit_that_disagrees_with_the_hint() {
    let docs = COMPLETE.replace(r#"unit = "rad""#, r#"unit = "deg""#);
    let problems = check_docs(wheel(docs.leak()), "game.wheel").unwrap_err();
    assert_eq!(
        problems,
        [
            "`game.wheel`: entry `game-wheel::Wheel`: field `angle` has unit `deg`, its descriptor `rad`"
        ]
    );
}

#[test]
fn the_docs_check_reports_missing_and_unknown_entries() {
    let problems = check_docs(wheel(SLOPPY), "game.wheel").unwrap_err();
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
[[entry]]
id = "dial.get"
kind = "capability"
summary = "Reads the dial."

[[entry.examples]]
lang = "eval"
code = "return 1;"

[[entry.examples]]
lang = "eval"
code = "throw new Error('no dial');"
"#;

struct Dial;

impl Module for Dial {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.dial", "0.1.0")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![("crates/game-dial/docs/dial.toml", DIAL)]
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
