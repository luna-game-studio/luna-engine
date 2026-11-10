use luna_app::testing::{check_capabilities, check_capability_ids, check_module};
use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_ecs::{ChannelDesc, ComponentDesc, FieldDesc, QueryState, ScalarKind, Stage, SystemDesc};
use serde_json::json;

struct Stub(&'static str);

impl Module for Stub {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.0, "0.1.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

/// An App with what the core examples refer to: a `game::Position` component, entity 0, a
/// `game::Hit` event channel, a `luna.renderer` module and a `game.rules` singleton.
fn core_fixture() -> App {
    let mut app = App::new();
    let field = |name: &str, offset| FieldDesc {
        name: name.into(),
        offset,
        kind: ScalarKind::F32,
        count: 1,
        hint: Default::default(),
    };
    let pos = app
        .registry
        .register_dynamic(ComponentDesc {
            name: "game::Position".into(),
            size: 8,
            align: 4,
            fields: vec![field("x", 0), field("y", 4)],
            ..Default::default()
        })
        .unwrap();
    app.registry.spawn_raw(&[(pos, &[0u8; 8])]).unwrap();
    let hit = ComponentDesc {
        name: "game::Hit".into(),
        size: 4,
        align: 4,
        fields: vec![field("damage", 0)],
        ..Default::default()
    };
    let ch = app
        .registry
        .register_channel(ChannelDesc {
            record: hit,
            capacity: 64,
            payload_bytes: 0,
        })
        .unwrap();
    app.registry
        .send_event(ch, &1.5f32.to_ne_bytes(), &[])
        .unwrap();
    app.add_module(Stub("luna.renderer")).unwrap();
    app.registry.singleton("game.rules");
    app
}

mod common;

luna_ecs::component! { pub struct Spin { pub speed: f32 } }

/// `game.spin`: owns `Spin`, a declared system labelled `game.spin.rotate` and one exclusive
/// system. `sloppy` breaks every manifest rule instead.
struct Spinner {
    sloppy: bool,
}

impl Module for Spinner {
    fn manifest(&self) -> ModuleManifest {
        if self.sloppy {
            ModuleManifest::new("Game Spin", "one").contract_components(&["Spin", "Gone"])
        } else {
            ModuleManifest::new("game.spin", "0.1.0")
                .provides_label("game.spin.rotate")
                .contract_components(&["Spin"])
        }
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry().register::<Spin>();
        let desc = SystemDesc {
            labels: vec!["game.spin.rotate".into()],
            ..SystemDesc::new("game.spin.rotate", Stage::Update)
        };
        ctx.system(desc, |_, _: &mut QueryState<&Spin>| {})?;
        let exclusive = if self.sloppy { 3 } else { 1 };
        for i in 0..exclusive {
            ctx.add_system(Stage::Update, format!("game.spin.whole_{i}"), |_| {});
        }
        Ok(())
    }
}

fn spinner(sloppy: bool) -> App {
    let mut app = App::new();
    app.add_module(Spinner { sloppy }).unwrap();
    app
}

#[test]
fn a_module_that_keeps_its_contract_passes_the_module_check() {
    check_module(|| spinner(false), "game.spin").unwrap();
}

#[test]
fn the_module_check_reports_every_broken_rule() {
    let problems = check_module(|| spinner(true), "Game Spin").unwrap_err();
    assert_eq!(
        problems,
        [
            "`Game Spin`: name must be `<owner>.<area>` using only a-z, 0-9 and _",
            "`Game Spin`: version `one` is not semver",
            "`Game Spin`: contract lists `Gone`, which it does not register",
            "`Game Spin`: system `game.spin.rotate` has label `game.spin.rotate`, which `provides.labels` does not list",
            "`Game Spin`: 3 exclusive systems; at most 2 may skip declaring their access",
        ]
    );
    let missing = check_module(App::new, "game.none").unwrap_err();
    assert_eq!(missing, ["no module named `game.none`"]);
}

#[test]
fn the_core_capabilities_pass_the_capability_check() {
    // `module.load`'s example loads `modules/libcounter.so` relative to the working directory.
    let built = common::install("check", "");
    let root = built.parent().unwrap();
    std::fs::create_dir_all(root.join("modules")).unwrap();
    std::fs::copy(&built, root.join("modules/libcounter.so")).unwrap();
    std::fs::write(root.join("modules/counter.luna"), common::manifest_text("")).unwrap();
    std::env::set_current_dir(root).unwrap();
    check_capabilities(core_fixture, "luna.core").unwrap();
}

/// Registers capabilities that break each rule.
struct Sloppy;

impl Module for Sloppy {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("sloppy", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let ok = |_: &mut App, _| Ok(json!({}));
        let good = |id: &str| CapabilityDesc {
            summary: "Does a thing.".into(),
            input_schema: json!({ "type": "object", "properties": { "n": { "type": "integer" } }, "required": ["n"] }),
            examples: vec![Example::new(json!({ "n": 1 }), "one")],
            ..CapabilityDesc::new(id, Effects::ReadOnly)
        };
        ctx.capability(good("sloppy.get"), ok)?;
        ctx.capability(good("sloppy.group.get"), ok)?;
        ctx.capability(good("sloppy..get"), ok)?;
        ctx.capability(
            CapabilityDesc {
                summary: " ".into(),
                ..good("sloppy.describe")
            },
            ok,
        )?;
        ctx.capability(
            CapabilityDesc {
                input_schema: json!({ "type": "string" }),
                ..good("sloppy.set")
            },
            ok,
        )?;
        ctx.capability(
            CapabilityDesc {
                examples: vec![],
                ..good("sloppy.list")
            },
            ok,
        )?;
        ctx.capability(good("Sloppy.Get"), ok)?;
        ctx.capability(
            CapabilityDesc {
                examples: vec![Example::new(json!({}), "forgot n")],
                ..good("sloppy.find")
            },
            ok,
        )?;
        ctx.capability(good("sloppy.frobnicate"), ok)?;
        ctx.capability(good("sloppy.group.thing"), ok)?;
        ctx.capability(good("other.get"), ok)?;
        // `ecs` belongs to the core module.
        ctx.capability(good("ecs.find"), ok)?;
        ctx.capability(good("sloppy.load"), |_, _| {
            Err(CapError::Failed("boom".into()))
        })
    }
}

#[test]
fn the_capability_check_reports_every_broken_rule() {
    let problems = check_capabilities(
        || {
            let mut app = App::new();
            app.add_module(Sloppy).unwrap();
            app
        },
        "sloppy",
    )
    .unwrap_err();
    let about = |id: &str| {
        problems
            .iter()
            .filter(|p| p.contains(&format!("`{id}`")))
            .count()
    };
    assert_eq!(about("sloppy.get"), 0, "{problems:#?}");
    assert_eq!(about("sloppy.group.get"), 0, "{problems:#?}");
    for id in [
        "sloppy.describe",
        "sloppy.set",
        "sloppy.list",
        "Sloppy.Get",
        "sloppy..get",
        "sloppy.find",
        "sloppy.load",
        "sloppy.frobnicate",
        "sloppy.group.thing",
        "other.get",
        "ecs.find",
    ] {
        assert_eq!(about(id), 1, "{id}: {problems:#?}");
    }
    assert!(problems.iter().any(|p| p.contains("boom")));
}

#[test]
fn a_module_without_capabilities_fails_the_check() {
    let problems = check_capabilities(
        || {
            let mut app = App::new();
            app.add_module(Stub("silent")).unwrap();
            app
        },
        "silent",
    )
    .unwrap_err();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("silent"));
}

/// Registers capabilities of the renderer's `render` area under its own module name.
struct Renderer;

impl Module for Renderer {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("luna.renderer", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                summary: "Counts things.".into(),
                examples: vec![Example::new(json!({}), "count")],
                ..CapabilityDesc::new("render.stats", Effects::ReadOnly)
            },
            |_, _| Ok(json!({})),
        )
    }
}

#[test]
fn a_module_may_own_an_area_named_other_than_itself() {
    let app = || {
        let mut app = App::new();
        app.add_module(Renderer).unwrap();
        app
    };
    check_capabilities(app, "luna.renderer").unwrap();
}

#[test]
fn ids_registered_before_the_verb_rule_get_no_exemption() {
    let problems = check_capability_ids(
        "luna.platform",
        ["platform.set_title", "platform.title.set"],
    );
    assert_eq!(problems.len(), 1, "{problems:#?}");
    assert!(problems[0].contains("`platform.set_title`"));
}
