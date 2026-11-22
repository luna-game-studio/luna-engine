//! Module manifests: `luna.module`, a `[module]` table with the manifest's fields and a
//! `[requires]` table from module name to version range, read from TOML natively and from its
//! JSON form everywhere.

use luna_app::{Determinism, ModuleManifest, builtin_tags};
use serde_json::json;

const TURRET: &str = "\
# The turret's manifest.
[module]
name = \"game.turret\"
version = \"0.1.0\"
script = \"turret.ts\"
docs = \"docs\"
provides.apis = { \"game.turret.v1\" = 2 }
uses.apis = { \"luna.physics.query.v1\" = 0 }
limits = { timeout_ms = 1250, memory_mb = 16 }

[requires]
\"luna.scene\" = \"*\"
\"luna.physics\" = \"^0.1\"
";

#[test]
fn requires_provides_and_uses_are_tables_keyed_by_name() {
    let m = ModuleManifest::from_text(TURRET, &builtin_tags()).unwrap();
    assert_eq!(m.name, "game.turret");
    assert_eq!(m.script.as_deref(), Some("turret.ts"));
    assert_eq!(m.library, None);
    assert_eq!(m.determinism, Determinism::Platform);
    assert_eq!(m.requires["luna.scene"], "*");
    assert_eq!(m.requires["luna.physics"], "^0.1");
    assert_eq!(m.provides.apis["game.turret.v1"], 2);
    assert_eq!(m.uses.apis["luna.physics.query.v1"], 0);
    assert_eq!((m.limits.timeout_ms, m.limits.memory_mb), (1250, 16));
    let built = ModuleManifest::new("game.turret", "0.1.0")
        .requires("luna.scene", "*")
        .requires("luna.physics", "^0.1")
        .provides_api("game.turret.v1", 2)
        .uses_api("luna.physics.query.v1", 0);
    assert_eq!(
        (&m.requires, &m.provides, &m.uses),
        (&built.requires, &built.provides, &built.uses)
    );

    // The JSON form is the same tree.
    let json = r#"{"module": {"name": "game.turret", "version": "0.1.0", "script": "turret.ts",
        "docs": "docs", "provides": {"apis": {"game.turret.v1": 2}},
        "uses": {"apis": {"luna.physics.query.v1": 0}},
        "limits": {"timeout_ms": 1250, "memory_mb": 16}},
        "requires": {"luna.scene": "*", "luna.physics": "^0.1"}}"#;
    assert_eq!(ModuleManifest::from_json(json, &builtin_tags()).unwrap(), m);
}

#[test]
fn an_unknown_manifest_key_names_its_line_and_the_nearest_keys() {
    let text = "[module]\nname = \"game.x\"\nversion = \"0.1.0\"\n\
                grants.registry_wirte = [\"luna.physics\"]\n";
    let e = ModuleManifest::from_text(text, &builtin_tags()).unwrap_err();
    assert!(e.starts_with("4:8: "), "{e}");
    assert!(e.contains("nearest known: `registry_write`"), "{e}");

    // The contract lists and labels are gone from the file.
    let text = "[module]\nname = \"game.x\"\nversion = \"0.1.0\"\n\
                contract.components = [\"Spin\"]\n";
    let e = ModuleManifest::from_text(text, &builtin_tags()).unwrap_err();
    assert!(e.starts_with("4:1: unknown key `contract`"), "{e}");

    // So is anything but `[module]` and `[requires]` at the top.
    let text = "[module]\nname = \"game.x\"\nversion = \"0.1.0\"\n\n[require]\n\"a.b\" = \"*\"\n";
    let e = ModuleManifest::from_text(text, &builtin_tags()).unwrap_err();
    assert!(
        e.starts_with("5:2: unknown key `require`; nearest known: `requires`"),
        "{e}"
    );
}

#[test]
fn a_when_table_in_a_manifest_applies_for_its_tags() {
    let text = "[module]\nname = \"game.x\"\nversion = \"0.1.0\"\nlimits.memory_mb = 64\n\n\
                [module.when.web]\nlimits.memory_mb = 16\n\n[requires.when.debug]\n\"a.b\" = \"*\"\n";
    let native = ModuleManifest::from_text(text, &["native", "release"]).unwrap();
    assert_eq!(native.limits.memory_mb, 64);
    assert_eq!(native.determinism, Determinism::None);
    assert!(native.requires.is_empty());
    let web = ModuleManifest::from_text(text, &["web", "debug"]).unwrap();
    assert_eq!(web.limits.memory_mb, 16);
    assert_eq!(web.requires["a.b"], "*");
}

#[test]
fn the_manifest_schema_leaves_determinism_optional() {
    let schema =
        ModuleManifest::file_schema(schemars::generate::SchemaSettings::draft07().into_generator());
    let schema = serde_json::to_value(schema).unwrap();
    let module = &schema["definitions"]["ModuleManifest"];
    assert_eq!(module["required"], json!(["name", "version"]));
    assert!(module["properties"]["determinism"].get("default").is_none());
}

#[test]
fn a_manifest_error_without_a_place_of_its_own_is_at_1_1() {
    let e =
        ModuleManifest::from_text("[requires]\n\"a.b\" = \"*\"\n", &builtin_tags()).unwrap_err();
    assert!(e.starts_with("1:1: "), "{e}");
    assert!(e.contains("`[module]` table"), "{e}");
    let e = ModuleManifest::from_json("{}", &builtin_tags()).unwrap_err();
    assert!(e.starts_with("1:1: "), "{e}");
}
