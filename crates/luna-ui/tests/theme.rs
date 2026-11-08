//! Themes as data: item names, type names and variations (Godot's `test_theme.cpp`).

use luna_ecs::World;
use luna_ui::style::*;
use luna_ui::text::UiFont;

fn world() -> World {
    let mut w = World::new();
    luna_ui::init(&mut w);
    w
}

/// One valid value of each data type.
fn valid_data(w: &mut World) -> Vec<ThemeValue> {
    let font = w.spawn((UiFont::default(),));
    let icon = luna_ui::draw::spawn_texture(w, 1, 1, vec![255; 4]);
    let style = w.spawn((UiStyleBoxFlat::default(),));
    vec![
        ThemeValue::Color([0.0, 0.0, 0.0, 1.0]),
        ThemeValue::Constant(42),
        ThemeValue::Font(Some(font)),
        ThemeValue::FontSize(42),
        ThemeValue::Icon(Some(icon)),
        ThemeValue::StyleBox(Some(style)),
    ]
}

const VALID_ITEM: &str = "valid_item_name";
const VALID_TYPE: &str = "ValidTypeName";
const GOOD_TYPES: [&str; 5] = ["", "CapitalizedName", "snake_cased_name", "42", "_Underscore_"];
const BAD_TYPES: [&str; 4] = [
    "With/Slash",
    "With Space",
    "With@various$symbols!",
    "contains_汉字",
];
const GOOD_ITEMS: [&str; 4] = ["CapitalizedName", "snake_cased_name", "42", "_Underscore_"];
const BAD_ITEMS: [&str; 5] = [
    "",
    "With/Slash",
    "With Space",
    "With@various$symbols!",
    "contains_汉字",
];

#[test]
fn good_type_names_are_accepted() {
    let mut w = world();
    for name in GOOD_TYPES {
        let t = spawn_theme(&mut w);
        assert!(add_type(&mut w, t, name).is_ok(), "add_type {name:?}");
        for v in valid_data(&mut w) {
            let t = spawn_theme(&mut w);
            assert!(set_item(&mut w, t, VALID_ITEM, name, v).is_ok());
            let t = spawn_theme(&mut w);
            assert!(add_item_type(&mut w, t, v.data_type(), name).is_ok());
        }
        if !name.is_empty() {
            let t = spawn_theme(&mut w);
            assert!(set_type_variation(&mut w, t, VALID_TYPE, name).is_ok());
            let t = spawn_theme(&mut w);
            assert!(set_type_variation(&mut w, t, name, VALID_TYPE).is_ok());
        }
    }
}

#[test]
fn bad_type_names_are_rejected() {
    let mut w = world();
    for name in BAD_TYPES {
        let t = spawn_theme(&mut w);
        assert!(add_type(&mut w, t, name).is_err(), "add_type {name:?}");
        for v in valid_data(&mut w) {
            let t = spawn_theme(&mut w);
            assert!(set_item(&mut w, t, VALID_ITEM, name, v).is_err());
            let t = spawn_theme(&mut w);
            assert!(add_item_type(&mut w, t, v.data_type(), name).is_err());
        }
        let t = spawn_theme(&mut w);
        assert!(set_type_variation(&mut w, t, VALID_TYPE, name).is_err());
        let t = spawn_theme(&mut w);
        assert!(set_type_variation(&mut w, t, name, VALID_TYPE).is_err());
    }
}

#[test]
fn good_item_names_are_set_and_renamed() {
    let mut w = world();
    for name in GOOD_ITEMS {
        for v in valid_data(&mut w) {
            let dt = v.data_type();
            let t = spawn_theme(&mut w);
            assert!(set_item(&mut w, t, name, VALID_TYPE, v).is_ok());
            assert!(has_item(&w, t, dt, name, VALID_TYPE));

            let t = spawn_theme(&mut w);
            set_item(&mut w, t, VALID_ITEM, VALID_TYPE, v).unwrap();
            assert!(rename_item(&mut w, t, dt, VALID_ITEM, name, VALID_TYPE).is_ok());
            assert!(!has_item(&w, t, dt, VALID_ITEM, VALID_TYPE));
            assert!(has_item(&w, t, dt, name, VALID_TYPE));
        }
    }
}

#[test]
fn bad_item_names_are_rejected() {
    let mut w = world();
    for name in BAD_ITEMS {
        for v in valid_data(&mut w) {
            let dt = v.data_type();
            let t = spawn_theme(&mut w);
            assert!(set_item(&mut w, t, name, VALID_TYPE, v).is_err());
            assert!(!has_item(&w, t, dt, name, VALID_TYPE));

            let t = spawn_theme(&mut w);
            set_item(&mut w, t, VALID_ITEM, VALID_TYPE, v).unwrap();
            assert!(rename_item(&mut w, t, dt, VALID_ITEM, name, VALID_TYPE).is_err());
            assert!(has_item(&w, t, dt, VALID_ITEM, VALID_TYPE));
            assert!(!has_item(&w, t, dt, name, VALID_TYPE));
        }
    }
}
