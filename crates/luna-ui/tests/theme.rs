//! Themes as data: item names, type names and variations (Godot's `test_theme.cpp`).

use luna_ecs::Registry;
use luna_ui::style::*;
use luna_ui::text::UiFont;

fn registry() -> Registry {
    let mut w = Registry::new();
    luna_ui::init(&mut w);
    w
}

/// One valid value of each data type.
fn valid_data(w: &mut Registry) -> Vec<ThemeValue> {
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
const GOOD_TYPES: [&str; 5] = [
    "",
    "CapitalizedName",
    "snake_cased_name",
    "42",
    "_Underscore_",
];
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
    let mut w = registry();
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
    let mut w = registry();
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
    let mut w = registry();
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
    let mut w = registry();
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

// The cascade: a node's own items, then its ancestors' themes nearest first, each trying the
// node's whole type chain, then the project theme and the default theme.

fn node(w: &mut Registry, kind: &str, parent: luna_ecs::Entity) -> luna_ecs::Entity {
    luna_ui::spawn(w, kind, Some(parent)).unwrap()
}

fn root(w: &mut Registry) -> luna_ecs::Entity {
    luna_ui::screen_root(w).unwrap()
}

fn give_theme(w: &mut Registry, e: luna_ecs::Entity, items: &[(&str, &str, ThemeValue)]) {
    let t = spawn_theme(w);
    for (ty, name, v) in items {
        set_item(w, t, name, ty, *v).unwrap();
    }
    w.get_mut::<luna_ui::UiStyle>(e).unwrap().theme = Some(t);
}

fn separation(w: &Registry, e: luna_ecs::Entity, ty: &str) -> i32 {
    resolve(w, e, DATA_CONSTANT, "separation", ty).int()
}

#[test]
fn a_nearer_theme_s_base_type_item_beats_a_farther_theme_s_exact_type_item() {
    let mut w = registry();
    let r = root(&mut w);
    let far = node(&mut w, "control", r);
    let near = node(&mut w, "control", far);
    let hbox = node(&mut w, "hbox", near);
    give_theme(
        &mut w,
        far,
        &[("HBoxContainer", "separation", ThemeValue::Constant(10))],
    );
    give_theme(
        &mut w,
        near,
        &[("BoxContainer", "separation", ThemeValue::Constant(7))],
    );
    assert_eq!(separation(&w, hbox, ""), 7);
    // Without the nearer theme, the farther one answers.
    w.get_mut::<luna_ui::UiStyle>(near).unwrap().theme = None;
    assert_eq!(separation(&w, hbox, ""), 10);
}

#[test]
fn the_project_theme_s_base_type_item_beats_the_default_theme_s_exact_type_item() {
    let mut w = registry();
    let r = root(&mut w);
    let hbox = node(&mut w, "hbox", r);
    assert_eq!(
        separation(&w, hbox, ""),
        4,
        "the default theme's HBoxContainer"
    );
    let project = spawn_theme(&mut w);
    set_item(
        &mut w,
        project,
        "separation",
        "Container",
        ThemeValue::Constant(9),
    )
    .unwrap();
    let s = luna_ui::settings_entity(&mut w).unwrap();
    w.get_mut::<luna_ui::UiSettings>(s).unwrap().project_theme = Some(project);
    assert_eq!(separation(&w, hbox, ""), 9);
}

#[test]
fn a_node_s_own_item_wins_only_for_its_own_type() {
    let mut w = registry();
    let r = root(&mut w);
    let hbox = node(&mut w, "hbox", r);
    give_theme(
        &mut w,
        r,
        &[("HBoxContainer", "separation", ThemeValue::Constant(10))],
    );
    set_override(&mut w, hbox, "separation", ThemeValue::Constant(2)).unwrap();
    assert_eq!(separation(&w, hbox, ""), 2);
    assert_eq!(separation(&w, hbox, "HBoxContainer"), 2);
    // Another type's items skip the node's own.
    assert_eq!(separation(&w, hbox, "VBoxContainer"), 4);
    clear_override(&mut w, hbox, DATA_CONSTANT, "separation").unwrap();
    assert_eq!(separation(&w, hbox, ""), 10);
}

#[test]
fn own_items_set_together_are_those_set_one_by_one() {
    let mut w = registry();
    let r = root(&mut w);
    let (one, all) = (node(&mut w, "hbox", r), node(&mut w, "hbox", r));
    let values = [
        ("separation", ThemeValue::Constant(3)),
        ("font_size", ThemeValue::FontSize(20)),
        ("separation", ThemeValue::Constant(5)),
    ];
    for (name, v) in values {
        set_override(&mut w, one, name, v).unwrap();
    }
    set_overrides(&mut w, all, values).unwrap();
    let id = w.register_blob(OVERRIDES_BLOB);
    assert_eq!(w.blob(one, id), w.blob(all, id));
    assert_eq!(separation(&w, all, ""), 5);
    // A bad name sets none of them.
    let bad = [
        ("font_size", ThemeValue::FontSize(9)),
        ("no such", ThemeValue::Constant(1)),
    ];
    assert!(set_overrides(&mut w, all, bad).is_err());
    assert_eq!(w.blob(one, id), w.blob(all, id));
}

#[test]
fn a_declared_variation_is_searched_before_its_base() {
    let mut w = registry();
    let r = root(&mut w);
    let hbox = node(&mut w, "hbox", r);
    let theme = spawn_theme(&mut w);
    set_item(
        &mut w,
        theme,
        "separation",
        "Spaced",
        ThemeValue::Constant(12),
    )
    .unwrap();
    w.get_mut::<luna_ui::UiStyle>(r).unwrap().theme = Some(theme);
    let spaced = w.intern("Spaced").0;
    w.get_mut::<luna_ui::UiStyle>(hbox).unwrap().variation = spaced;
    // Items of an undeclared variation are not searched.
    assert_eq!(separation(&w, hbox, ""), 4);
    set_type_variation(&mut w, theme, "Spaced", "HBoxContainer").unwrap();
    assert_eq!(separation(&w, hbox, ""), 12);
    assert_eq!(separation(&w, hbox, "Spaced"), 12);
    // The variation's chain ends in its class's chain.
    set_item(&mut w, theme, "x", "Container", ThemeValue::Constant(3)).unwrap();
    assert_eq!(resolve(&w, hbox, DATA_CONSTANT, "x", "").int(), 3);
}

#[test]
fn a_theme_s_default_font_answers_every_font_except_a_variation_s() {
    let mut w = registry();
    let r = root(&mut w);
    let label = node(&mut w, "label", r);
    let font = w.spawn((UiFont::default(),));
    let theme = spawn_theme(&mut w);
    w.get_mut::<UiTheme>(theme).unwrap().default_font = Some(font);
    w.get_mut::<luna_ui::UiStyle>(r).unwrap().theme = Some(theme);
    assert_eq!(
        resolve(&w, label, DATA_FONT, "font", "").entity(),
        Some(font)
    );
    // A declared variation only has the fonts it sets: the lookup moves on to its base.
    set_type_variation(&mut w, theme, "Big", "Label").unwrap();
    let big = w.intern("Big").0;
    w.get_mut::<luna_ui::UiStyle>(label).unwrap().variation = big;
    let size = |w: &Registry| resolve(w, label, DATA_FONT_SIZE, "font_size", "").int();
    w.get_mut::<UiTheme>(theme).unwrap().default_font_size = 30;
    assert_eq!(
        size(&w),
        30,
        "the theme's default answers the base type Label"
    );
    set_item(&mut w, theme, "font_size", "Big", ThemeValue::FontSize(40)).unwrap();
    assert_eq!(size(&w), 40);
}

#[test]
fn a_missing_item_falls_back_to_black_zero_and_the_fallback_box() {
    let mut w = registry();
    let r = root(&mut w);
    let c = node(&mut w, "control", r);
    assert_eq!(
        resolve(&w, c, DATA_COLOR, "nothing", "").color(),
        [0.0, 0.0, 0.0, 1.0]
    );
    assert_eq!(resolve(&w, c, DATA_CONSTANT, "nothing", "").int(), 0);
    assert!(!has(&w, c, DATA_STYLEBOX, "nothing", ""));
    let fallback = resolve(&w, c, DATA_STYLEBOX, "nothing", "")
        .entity()
        .unwrap();
    let b = *w.get::<UiStyleBoxFlat>(fallback).unwrap();
    assert_eq!(b.bg_color, [1.0, 0.365, 0.365, 1.0]);
    assert_eq!(b.border_widths, [2; 4]);
    assert!(!b.draw_center);
    assert_eq!(resolve(&w, c, DATA_FONT_SIZE, "font_size", "").int(), 16);
}
