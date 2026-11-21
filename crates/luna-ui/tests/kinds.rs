//! Names, kinds and settings are Registry data: symbols, `UiKindDef` entities and the `luna.ui`
//! singleton.

use luna_ecs::{Registry, Symbol};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

#[test]
fn kind_and_event_names_are_registry_symbols() {
    let mut ui = UiTestApp::new();
    let label = ui.spawn("label", ui.root);
    let kind = ui.get::<UiKind>(label).kind;
    assert_eq!(ui.registry().symbol_name(Symbol(kind)), Some("label"));
    ui.step();
    let ev = ui
        .events()
        .into_iter()
        .next()
        .expect("the first layout sends events");
    let name = ui
        .registry()
        .symbol_name(Symbol(ev.0.kind))
        .unwrap()
        .to_string();
    assert!(
        ["resized", "rect_changed", "minimum_size_changed"].contains(&name.as_str()),
        "{name}"
    );
}

#[test]
fn the_settings_live_on_the_luna_ui_singleton() {
    let mut ui = UiTestApp::new();
    let single = ui
        .registry()
        .find_singleton(UI)
        .expect("luna.ui has a singleton");
    assert_eq!(settings_entity(ui.registry()), Some(single));
    assert!(ui.registry().get::<UiSettings>(single).is_some());
}

fn kind_names(registry: &mut Registry) -> Vec<String> {
    let mut q = registry.query::<&UiKindDef>();
    let mut names = Vec::new();
    q.for_each(registry, |d| names.push(d.name));
    let names = names
        .into_iter()
        .map(|n| registry.symbol_name(Symbol(n)).unwrap().to_string());
    names.collect()
}

#[test]
fn the_built_in_kinds_are_kind_definition_entities() {
    let mut ui = UiTestApp::new();
    let names = kind_names(ui.registry());
    for kind in [
        "control",
        "box",
        "hbox",
        "vbox",
        "center",
        "label",
        "panel_container",
        "margin",
        "aspect",
        "grid",
        "flow",
        "hflow",
        "vflow",
    ] {
        assert!(names.iter().any(|n| n == kind), "{kind} in {names:?}");
    }
}

#[test]
fn the_default_module_defines_only_basic_kinds_and_the_video_player() {
    let mut ui = UiTestApp::new();
    let mut names = kind_names(ui.registry());
    names.sort();
    assert_eq!(
        names,
        [
            "aspect",
            "box",
            "button",
            "center",
            "check_box",
            "check_button",
            "color_rect",
            "control",
            "flow",
            "grid",
            "hbox",
            "hflow",
            "hscroll_bar",
            "hseparator",
            "hslider",
            "label",
            "line_edit",
            "link_button",
            "margin",
            "menu_item",
            "nine_patch_rect",
            "panel",
            "panel_container",
            "popup",
            "popup_menu",
            "popup_panel",
            "progress_bar",
            "rich_text_label",
            "scroll_container",
            "sub_viewport_container",
            "text_edit",
            "texture_button",
            "texture_progress_bar",
            "texture_rect",
            "vbox",
            "vflow",
            "video_player",
            "vscroll_bar",
            "vseparator",
            "vslider",
            "window",
        ]
    );
}

/// A kind defined at run time: a node ignoring the mouse, styled as a label, at least 40 × 20.
fn define_badge(registry: &mut Registry) -> u32 {
    let name = registry.intern("game.badge").0;
    let place = UiPlace {
        min_size: [40.0, 20.0],
        ..UiPlace::default()
    };
    let mouse = UiMouse {
        filter: MOUSE_IGNORE,
        ..UiMouse::default()
    };
    let style = UiStyle {
        type_name: registry.intern("Label").0,
        ..UiStyle::default()
    };
    registry.spawn((UiKindDef { name }, place, mouse, style));
    name
}

#[test]
fn a_kind_defined_as_data_gives_new_nodes_its_values() {
    let mut ui = UiTestApp::new();
    define_badge(ui.registry());
    let badge = ui.spawn("game.badge", ui.root);
    ui.step();
    assert_eq!(ui.get::<UiMouse>(badge).filter, MOUSE_IGNORE);
    assert_eq!(ui.size(badge), [40.0, 20.0]);
    let ty = ui.get::<UiStyle>(badge).type_name;
    assert_eq!(ui.registry().symbol_name(Symbol(ty)), Some("Label"));
    assert!(ui.registry().get::<UiKindDef>(badge).is_none());
}

#[test]
fn a_batch_gives_each_parent_a_node_of_the_kind_attached_last() {
    let mut ui = UiTestApp::new();
    define_badge(ui.registry());
    let root = ui.root;
    let boxes = [ui.spawn("vbox", root), ui.spawn("hbox", root)];
    let first = ui.spawn("label", boxes[0]);
    let badges = spawn_batch(ui.registry(), "game.badge", &boxes).unwrap();
    ui.step();
    assert_eq!(
        tree::children(ui.registry(), boxes[0]),
        vec![first, badges[0]]
    );
    assert_eq!(tree::children(ui.registry(), boxes[1]), vec![badges[1]]);
    for b in badges {
        assert_eq!(ui.get::<UiMouse>(b).filter, MOUSE_IGNORE);
        assert_eq!(ui.size(b), [40.0, 20.0]);
        assert!(ui.registry().get::<UiKindDef>(b).is_none());
    }
    let err = spawn_batch(ui.registry(), "nope", &boxes).unwrap_err();
    assert!(err.contains("unknown UI kind `nope`"), "{err}");
}

#[test]
fn an_entity_given_only_a_kind_becomes_a_node_of_that_kind_next_frame() {
    let mut ui = UiTestApp::new();
    let kind = define_badge(ui.registry());
    let root = ui.root;
    let w = ui.registry();
    let e = w.spawn((UiKind { kind },));
    w.attach(e, root, None).unwrap();
    let mouse = UiMouse {
        filter: MOUSE_PASS,
        ..UiMouse::default()
    };
    w.insert(e, (mouse,));
    ui.step();
    assert!(ui.registry().get::<UiNode>(e).is_some());
    assert_eq!(ui.size(e), [40.0, 20.0]);
    assert_eq!(
        ui.get::<UiMouse>(e).filter,
        MOUSE_PASS,
        "values the entity already has stay"
    );
    assert_eq!(tree::children(ui.registry(), root), vec![e]);
}

#[test]
fn spawning_an_unknown_kind_names_the_known_ones() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let err = spawn(ui.registry(), "nope", Some(root)).unwrap_err();
    assert!(err.contains("unknown UI kind `nope`"), "{err}");
    assert!(err.contains("label"), "{err}");
}

#[test]
fn a_node_given_a_box_later_resolves_the_box_theme_items() {
    let mut ui = UiTestApp::new();
    let c = ui.spawn("control", ui.root);
    ui.step();
    let blob = ui.registry().register_blob(style::RESOLVED_BLOB);
    assert_eq!(ui.registry().blob(c, blob), None);
    ui.registry().insert(c, (UiBox::default(),));
    ui.step();
    assert_eq!(
        ui.registry().blob(c, blob).map(<[u8]>::len),
        Some(32),
        "the item list, then `separation`"
    );
}
