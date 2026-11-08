use luna_app::testing::check_capabilities;
use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_ecs::{ChannelDesc, ComponentDesc, FieldDesc, ScalarKind};
use serde_json::json;

struct Stub(&'static str);

impl Module for Stub {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.0, "0.1.0", &[])
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

/// An App with what the core examples refer to: a `game::Position` component, entity 0, a
/// `game::Hit` event channel and a `luna.renderer` module.
fn core_fixture() -> App {
    let mut app = App::new();
    let field = |name: &str, offset| FieldDesc {
        name: name.into(),
        offset,
        kind: ScalarKind::F32,
        count: 1,
    };
    let pos = app
        .world
        .register_dynamic(ComponentDesc {
            name: "game::Position".into(),
            size: 8,
            align: 4,
            fields: vec![field("x", 0), field("y", 4)],
        })
        .unwrap();
    app.world.spawn_raw(&[(pos, &[0u8; 8])]).unwrap();
    let hit = ComponentDesc {
        name: "game::Hit".into(),
        size: 4,
        align: 4,
        fields: vec![field("damage", 0)],
    };
    let ch = app
        .world
        .register_channel(ChannelDesc {
            record: hit,
            capacity: 64,
            payload_bytes: 0,
        })
        .unwrap();
    app.world
        .send_event(ch, &1.5f32.to_ne_bytes(), &[])
        .unwrap();
    app.add_module(Stub("luna.renderer")).unwrap();
    app
}

mod common;

#[test]
fn the_core_capabilities_pass_the_capability_check() {
    // `module.load_hot`'s example loads `modules/counter.wasm` relative to the working directory.
    let built = common::install("check", common::Target::Wasm, "");
    let root = built.parent().unwrap();
    std::fs::create_dir_all(root.join("modules")).unwrap();
    std::fs::copy(&built, root.join("modules/counter.wasm")).unwrap();
    std::env::set_current_dir(root).unwrap();
    check_capabilities(core_fixture, "luna.core").unwrap();
}

/// Registers capabilities that break each rule.
struct Sloppy;

impl Module for Sloppy {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("sloppy", "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let ok = |_: &mut App, _| Ok(json!({}));
        let good = |id: &str| CapabilityDesc {
            summary: "Does a thing.".into(),
            input_schema: json!({ "type": "object", "properties": { "n": { "type": "integer" } }, "required": ["n"] }),
            examples: vec![Example::new(json!({ "n": 1 }), "one")],
            ..CapabilityDesc::new(id, Effects::ReadOnly)
        };
        ctx.capability(good("sloppy.fine"), ok)?;
        ctx.capability(good("sloppy.group.fine"), ok)?;
        ctx.capability(good("sloppy..empty_group"), ok)?;
        ctx.capability(
            CapabilityDesc {
                summary: " ".into(),
                ..good("sloppy.no_summary")
            },
            ok,
        )?;
        ctx.capability(
            CapabilityDesc {
                input_schema: json!({ "type": "string" }),
                ..good("sloppy.bad_schema")
            },
            ok,
        )?;
        ctx.capability(
            CapabilityDesc {
                examples: vec![],
                ..good("sloppy.no_examples")
            },
            ok,
        )?;
        ctx.capability(good("Sloppy.BadId"), ok)?;
        ctx.capability(
            CapabilityDesc {
                examples: vec![Example::new(json!({}), "forgot n")],
                ..good("sloppy.missing_arg")
            },
            ok,
        )?;
        ctx.capability(good("sloppy.fails"), |_, _| {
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
    assert_eq!(about("sloppy.fine"), 0, "{problems:#?}");
    assert_eq!(about("sloppy.group.fine"), 0, "{problems:#?}");
    for id in [
        "sloppy.no_summary",
        "sloppy.bad_schema",
        "sloppy.no_examples",
        "Sloppy.BadId",
        "sloppy..empty_group",
        "sloppy.missing_arg",
        "sloppy.fails",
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
