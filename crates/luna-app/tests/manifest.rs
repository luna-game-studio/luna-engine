//! Module manifests in their text form: a `[module <name>]` header with the manifest's fields,
//! and a `[requires <module> version=…]` section per requirement.

use luna_app::{ModuleManifest, builtin_tags};

const EXAMPLE: &str =
    include_str!("../../../docs/design/assets-examples/modules/combat/combat.luna");

#[test]
fn a_manifest_round_trips_through_its_text() {
    let m = ModuleManifest::from_text(EXAMPLE, &builtin_tags()).unwrap();
    let mut expected = ModuleManifest::new("game.combat", "0.1.0")
        .contract_components(&[
            "luna-example-gameplay::Health",
            "luna-example-gameplay::DamageZone",
            "luna-example-gameplay::Inside",
        ])
        .contract_channels(&["luna-example-gameplay::HitEvent"])
        .docs_dir("docs")
        .requires("luna.physics", "^0.1")
        .requires("luna.logic", "^0.1");
    expected.abi = Some("2.5".into());
    assert_eq!(m, expected);

    // Written back, it is the example without its comments: defaults are left out.
    let uncommented: String = EXAMPLE
        .lines()
        .filter(|l| !l.starts_with("//"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert_eq!(m.to_text(), uncommented);

    let full = ModuleManifest::new("game.full", "1.2.0")
        .provides_label("game.full.move")
        .provides_api("game.full.v1", 2)
        .uses_api("luna.physics.query.v1", 0)
        .contract_blobs(&["game.full::path"]);
    let mut full = full;
    full.grants.registry_write = vec!["luna.physics".into()];
    full.grants.gpu = true;
    full.limits.memory_mb = 16;
    let text = full.to_text();
    assert!(
        text.contains("provides.apis = [{name = game.full.v1, minor = 2}]\n"),
        "{text}"
    );
    assert_eq!(
        ModuleManifest::from_text(&text, &builtin_tags()).unwrap(),
        full
    );

    // A contract that lists nothing still is one: the module may register nothing.
    let empty = ModuleManifest::new("game.empty", "0.1.0").contract_components(&[]);
    assert_eq!(
        ModuleManifest::from_text(&empty.to_text(), &builtin_tags()).unwrap(),
        empty
    );
}

#[test]
fn an_unknown_manifest_key_is_an_error_with_its_line() {
    let e = ModuleManifest::from_text(
        "[module game.combat]\nversion = \"0.1.0\"\ngrants.wrold_write = [luna.physics]\n",
        &builtin_tags(),
    )
    .unwrap_err();
    assert!(e.starts_with("3:1: "), "{e}");
    assert!(e.contains("wrold_write"), "{e}");
}
