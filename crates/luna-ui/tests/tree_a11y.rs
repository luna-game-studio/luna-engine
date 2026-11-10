//! Trees for a screen reader: the tree, its rows as nested tree items with their expanded and
//! selected states, the cursor row as the reader's focus, and a reader's actions on rows.

use luna_ecs::Entity;
use luna_platform::A11yData;
use luna_platform::InputEvent;
use luna_platform::accesskit::{Action, Role, Toggled};
use luna_ui::a11y::node_id;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn tree(ui: &mut UiTestApp) -> Entity {
    let t = ui.spawn("tree", ui.root);
    set_size(ui.registry(), t, [200.0, 300.0], false).unwrap();
    t
}

fn add(ui: &mut UiTestApp, t: Entity, parent: Option<Entity>, text: &str) -> Entity {
    let e = create_tree_item(ui.registry(), t, parent, -1).unwrap();
    set_item_text(ui.registry(), e, 0, text).unwrap();
    e
}

fn act(ui: &mut UiTestApp, e: Entity, action: &str) {
    ui.input(vec![InputEvent::Accessibility {
        node: e.to_bits(),
        action: action.into(),
        data: A11yData::None,
    }]);
}

#[test]
fn a_tree_shows_its_rows_as_nested_tree_items() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui);
    set_tree_columns(ui.registry(), t, 2).unwrap();
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    set_item_text(ui.registry(), a, 1, "12 KB").unwrap();
    let a1 = add(&mut ui, t, Some(a), "a1");
    let b = add(&mut ui, t, None, "b");
    set_cell_mode(ui.registry(), b, 0, CELL_MODE_CHECK).unwrap();
    set_item_text(ui.registry(), b, 0, "b").unwrap();
    set_item_checked(ui.registry(), b, 0, true).unwrap();
    set_item_collapsed(ui.registry(), a, true).unwrap();
    select_cell(ui.registry(), b, 0).unwrap();
    ui.step();
    let tr = ui.a11y_tree();
    let n = tr.node(t);
    assert_eq!(n.role(), Role::Tree);
    assert_eq!(n.children(), [node_id(root)], "the parts are left out");
    let r = tr.node(root);
    assert_eq!((r.role(), r.label()), (Role::TreeItem, Some("root")));
    assert_eq!(r.children(), [node_id(a), node_id(b)]);
    assert_eq!(r.is_expanded(), Some(true));
    let na = tr.node(a);
    assert_eq!(na.label(), Some("a, 12 KB"), "the shown cells, in order");
    assert_eq!(na.is_expanded(), Some(false));
    assert!(na.children().is_empty(), "a folded row hides its children");
    assert!(tr.get(a1).is_none());
    let nb = tr.node(b);
    assert_eq!(
        nb.is_expanded(),
        None,
        "a row without children does not fold"
    );
    assert_eq!(nb.is_selected(), Some(true));
    assert_eq!(na.is_selected(), Some(false));
    assert_eq!(nb.toggled(), Some(Toggled::True));
    for action in [Action::Click, Action::Focus, Action::ScrollIntoView] {
        assert!(nb.supports_action(action));
    }
    assert!(na.supports_action(Action::Expand));
    assert!(r.supports_action(Action::Collapse));
    // A hidden root leaves its children at the top; a hidden row is left out.
    ui.get_mut::<UiTree>(t).hide_root = true;
    set_item_visible(ui.registry(), b, false).unwrap();
    ui.step();
    assert_eq!(ui.a11y_tree().node(t).children(), [node_id(a)]);
}

#[test]
fn the_cursor_row_of_a_focused_tree_is_the_readers_focus() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui);
    add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    ui.step();
    grab_focus(ui.registry(), t).unwrap();
    ui.step();
    assert_eq!(ui.a11y_tree().focus, node_id(t));
    select_cell(ui.registry(), a, 0).unwrap();
    ui.step();
    assert_eq!(ui.a11y_tree().focus, node_id(a));
}

#[test]
fn a_reader_folds_selects_and_activates_rows() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    ui.step();
    ui.events();
    act(&mut ui, root, "collapse");
    assert!(ui.get::<UiTreeItem>(root).collapsed);
    act(&mut ui, root, "expand");
    assert!(!ui.get::<UiTreeItem>(root).collapsed);
    act(&mut ui, a, "focus");
    assert_eq!(tree_cursor(ui.registry(), t), Some((a, 0)));
    act(&mut ui, a, "blur");
    assert!(!is_cell_selected(ui.registry(), a, 0));
    ui.events();
    act(&mut ui, root, "click");
    let kinds: Vec<(String, Option<Entity>)> = ui
        .events()
        .into_iter()
        .map(|(e, _)| (ui.kind_name(e.kind), e.item))
        .filter(|(k, _)| k != "draw")
        .collect();
    let a11y_events: Vec<_> = kinds
        .iter()
        .filter(|(k, _)| {
            ["cell_selected", "item_selected", "item_activated", "action"].contains(&k.as_str())
        })
        .cloned()
        .collect();
    assert_eq!(
        a11y_events,
        [
            ("cell_selected".to_string(), Some(root)),
            ("item_selected".to_string(), Some(root)),
            ("item_activated".to_string(), Some(root)),
            ("action".to_string(), Some(root)),
        ]
    );
}
