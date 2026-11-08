use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use serde_json::json;

/// Registers the given capability ids, each echoing its arguments.
struct Caps(&'static str, &'static [&'static str]);

impl Module for Caps {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.0, "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        for id in self.1 {
            ctx.capability(CapabilityDesc::new(*id, Effects::ReadOnly), |_, args| {
                Ok(args)
            })?;
        }
        Ok(())
    }
}

#[test]
fn an_unknown_capability_id_suggests_the_closest_ids() {
    let mut app = App::new();
    app.add_module(Caps("game", &["scene.load", "scene.save", "audio.play"]))
        .unwrap();
    match app.invoke("scene.lod", json!({})).unwrap_err() {
        CapError::Unknown { id, suggestions } => {
            assert_eq!(id, "scene.lod");
            assert_eq!(suggestions.first().map(String::as_str), Some("scene.load"));
            assert!(suggestions.len() <= 3);
        }
        e => panic!("unexpected {e:?}"),
    }
}

#[test]
fn two_modules_cannot_register_the_same_capability_id() {
    let mut app = App::new();
    app.add_module(Caps("a", &["x.do"])).unwrap();
    let err = app.add_module(Caps("b", &["x.do"])).unwrap_err();
    assert_eq!(
        err,
        ModuleError::DuplicateCapability {
            id: "x.do".into(),
            owner: "a".into()
        }
    );
}

#[test]
fn the_catalog_serializes_to_json_with_its_version() {
    let mut app = App::new();
    let desc = CapabilityDesc {
        title: "Play sound".into(),
        summary: "Plays a sound once.".into(),
        description: "Plays `clip` at `volume`.".into(),
        keywords: vec!["sound".into()],
        input_schema: json!({ "type": "object", "properties": { "clip": { "type": "string" } }, "required": ["clip"] }),
        output_schema: Some(json!({ "type": "object" })),
        idempotent: true,
        examples: vec![Example::new(
            json!({ "clip": "boom" }),
            "play the boom clip",
        )],
        docs: vec!["audio".into()],
        since: "0.1.0".into(),
        ..CapabilityDesc::new("audio.play", Effects::Mutating)
    };
    struct Audio(CapabilityDesc);
    impl Module for Audio {
        fn manifest(&self) -> ModuleManifest {
            ModuleManifest::new("audio", "0.1.0", &[])
        }
        fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
            ctx.capability(self.0.clone(), |_, _| Ok(json!({})))
        }
    }
    app.add_module(Audio(desc)).unwrap();
    let catalog = app.catalog_json();
    assert_eq!(catalog["version"], json!(app.catalog_version()));
    let audio = catalog["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "audio.play")
        .unwrap();
    assert_eq!(
        *audio,
        json!({
            "id": "audio.play",
            "title": "Play sound",
            "summary": "Plays a sound once.",
            "description": "Plays `clip` at `volume`.",
            "keywords": ["sound"],
            "input_schema": { "type": "object", "properties": { "clip": { "type": "string" } }, "required": ["clip"] },
            "output_schema": { "type": "object" },
            "effects": "mutating",
            "idempotent": true,
            "examples": [{ "args": { "clip": "boom" }, "note": "play the boom clip" }],
            "docs": ["audio"],
            "module": "audio",
            "since": "0.1.0",
            "deprecated": null,
            "aliases": [],
        })
    );
}

#[test]
fn a_capability_descriptor_round_trips_through_json() {
    let desc = CapabilityDesc {
        title: "Spawn".into(),
        summary: "Spawns things.".into(),
        description: "Long text.".into(),
        keywords: vec!["spawn".into()],
        input_schema: json!({ "type": "object", "properties": { "n": { "type": "integer" } }, "required": ["n"] }),
        output_schema: Some(json!({ "type": "object" })),
        idempotent: true,
        examples: vec![Example::new(json!({ "n": 1 }), "one")],
        docs: vec!["docs.spawning".into()],
        module: "game".into(),
        since: "0.2.0".into(),
        deprecated: Some("use `game.create`".into()),
        aliases: vec!["game.make".into()],
        ..CapabilityDesc::new("game.spawn", Effects::Destructive)
    };
    assert_eq!(CapabilityDesc::from_json(&desc.to_json()).unwrap(), desc);
}

#[test]
fn a_capability_descriptor_needs_an_id_and_known_effects() {
    assert!(CapabilityDesc::from_json(&json!({ "effects": "read_only" })).is_err());
    assert!(CapabilityDesc::from_json(&json!({ "id": "a.b", "effects": "sometimes" })).is_err());
}

/// Registers one capability with the given aliases, echoing its arguments.
struct Aliased(&'static str, &'static str, &'static [&'static str]);

impl Module for Aliased {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.0, "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let desc = CapabilityDesc {
            aliases: self.2.iter().map(|a| a.to_string()).collect(),
            ..CapabilityDesc::new(self.1, Effects::ReadOnly)
        };
        ctx.capability(desc, |_, args| Ok(args))
    }
}

#[test]
fn the_catalog_names_the_module_that_owns_each_capability() {
    let mut app = App::new();
    app.add_module(Caps("game", &["scene.load"])).unwrap();
    assert_eq!(app.capabilities().get("scene.load").unwrap().module, "game");
}

#[test]
fn an_alias_invokes_and_describes_the_renamed_capability() {
    let mut app = App::new();
    app.add_module(Aliased("game", "scene.body.create", &["scene.create_body"]))
        .unwrap();
    assert_eq!(
        app.invoke("scene.create_body", json!({ "n": 1 })).unwrap(),
        json!({ "n": 1 })
    );
    assert_eq!(
        app.capabilities().get("scene.create_body").unwrap().id,
        "scene.body.create"
    );
    app.disable_module("game").unwrap();
    assert!(app.invoke("scene.create_body", json!({})).is_err());
}

#[test]
fn an_alias_cannot_take_an_id_another_capability_has() {
    let mut app = App::new();
    app.add_module(Caps("a", &["x.get"])).unwrap();
    let err = app
        .add_module(Aliased("b", "x.find", &["x.get"]))
        .unwrap_err();
    assert_eq!(
        err,
        ModuleError::DuplicateCapability {
            id: "x.get".into(),
            owner: "a".into()
        }
    );
    app.add_module(Aliased("d", "y.find", &["y.old"])).unwrap();
    let err = app.add_module(Aliased("e", "y.old", &[])).unwrap_err();
    assert_eq!(
        err,
        ModuleError::DuplicateCapability {
            id: "y.old".into(),
            owner: "d".into()
        }
    );
}
