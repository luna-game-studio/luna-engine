//! References: strings with their sigils.

use luna_data::{AssetId, Reference};

fn id(text: &str) -> Option<AssetId> {
    Some(AssetId::parse(text).unwrap())
}

#[test]
fn references_parse_and_print_in_every_form() {
    let forms = [
        (
            "@cube.lvgm#14xjzccnr6",
            Reference::Asset {
                path: "cube.lvgm".into(),
                id: id("14xjzccnr6"),
                part: None,
            },
        ),
        (
            "@models/ship.gltf#w84e430t70:textures/hull_albedo",
            Reference::Asset {
                path: "models/ship.gltf".into(),
                id: id("w84e430t70"),
                part: Some("textures/hull_albedo".into()),
            },
        ),
        (
            "@prefabs/crate.scene.toml",
            Reference::Asset {
                path: "prefabs/crate.scene.toml".into(),
                id: None,
                part: None,
            },
        ),
        (
            "@models/ship.gltf:scene",
            Reference::Asset {
                path: "models/ship.gltf".into(),
                id: None,
                part: Some("scene".into()),
            },
        ),
        ("&floor_shape", Reference::Name("floor_shape".into())),
        ("&crate_2/lid", Reference::Name("crate_2/lid".into())),
        ("", Reference::None),
    ];
    for (text, reference) in forms {
        assert_eq!(Reference::parse(text).as_ref(), Ok(&reference), "{text}");
        assert_eq!(reference.to_string(), text);
    }
    for bad in [
        "floor",
        "@",
        "&",
        "@cube.lvgm#14xjz",
        "@a#14xjzccnr6:",
        "@:scene",
    ] {
        assert!(Reference::parse(bad).is_err(), "{bad:?} is no reference");
    }
}

#[test]
fn a_path_with_a_hash_or_colon_cannot_be_referenced() {
    for path in ["models/ship#2.gltf", "c:/ship.gltf"] {
        let err = Reference::asset(path, None, None).unwrap_err();
        assert!(err.contains("may not hold # or :"), "{err}");
    }
    assert_eq!(
        Reference::asset("models/ship.gltf", id("w84e430t70"), Some("scene"))
            .unwrap()
            .to_string(),
        "@models/ship.gltf#w84e430t70:scene"
    );
}
