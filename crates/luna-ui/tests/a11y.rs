//! Accessibility: the AccessKit tree of the UI, its incremental updates for a screen reader,
//! a reader's actions, announcements and the live region (scenarios of the per-control table;
//! Godot has no accessibility tests).

use luna_ecs::Entity;
use luna_platform::accesskit::{Action, HasPopup, Node, NodeId, Role, Toggled};
use luna_platform::{A11yData, InputEvent, Services};
use luna_ui::a11y::{self, A11yTree, WINDOW_NODE, node_id};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn services(ui: &mut UiTestApp) -> Services {
    luna_platform_module::services(ui.registry()).unwrap()
}

/// A node of `kind` placed at (10, 10), 100 × 30, under the screen root, laid out.
fn spawn(ui: &mut UiTestApp, kind: &str, text: &str) -> Entity {
    let root = ui.root;
    let e = ui.spawn(kind, root);
    text::set_text(ui.registry(), e, text);
    set_position(ui.registry(), e, [10.0, 10.0], false).unwrap();
    set_size(ui.registry(), e, [100.0, 30.0], false).unwrap();
    ui.step();
    e
}

fn node(ui: &mut UiTestApp, e: Entity) -> Node {
    ui.a11y_tree().node(e).clone()
}

#[test]
fn the_window_holds_the_screen_root_which_holds_its_nodes() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    let tree = ui.a11y_tree();
    assert_eq!(tree.root, WINDOW_NODE);
    assert_eq!(tree.nodes[&WINDOW_NODE].role(), Role::Window);
    assert!(
        tree.nodes[&WINDOW_NODE]
            .children()
            .contains(&node_id(ui.root))
    );
    assert_eq!(tree.node(ui.root).children(), [node_id(b)]);
    let n = tree.node(b);
    assert_eq!(n.role(), Role::Button);
    assert_eq!(n.label(), Some("OK"));
    assert!(n.supports_action(Action::Click));
    assert!(n.supports_action(Action::Focus));
    let r = n.bounds().unwrap();
    let [w, h] = ui.size(b);
    assert_eq!(
        (r.x0, r.y0, r.x1, r.y1),
        (10.0, 10.0, 10.0 + w as f64, 10.0 + h as f64)
    );
}

#[test]
fn hidden_nodes_and_their_subtrees_are_left_out() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    ui.get_mut::<UiCanvas>(b).visible = false;
    ui.step();
    assert!(ui.a11y_tree().node(ui.root).children().is_empty());
    assert!(ui.a11y_tree().get(b).is_none());
}

#[test]
fn buttons_show_their_kind_and_state() {
    use luna_ui::widgets::button::{UiButtonGroup, UiPressable};
    let mut ui = UiTestApp::new();
    let check = spawn(&mut ui, "check_box", "Sound");
    let switch = spawn(&mut ui, "check_button", "Music");
    let link = spawn(&mut ui, "link_button", "Site");
    let radio = spawn(&mut ui, "check_box", "A");
    let group = ui.registry().spawn((UiButtonGroup::default(),));
    ui.get_mut::<UiPressable>(radio).group = Some(group);
    ui.get_mut::<UiPressable>(check).pressed = true;
    ui.get_mut::<UiPressable>(link).disabled = true;
    let uri = ui.registry().register_blob("luna-ui::uri");
    ui.registry()
        .set_blob(link, uri, b"https://example.com".to_vec());
    ui.step();
    let n = node(&mut ui, check);
    assert_eq!(
        (n.role(), n.toggled()),
        (Role::CheckBox, Some(Toggled::True))
    );
    let n = node(&mut ui, switch);
    assert_eq!(
        (n.role(), n.toggled()),
        (Role::Switch, Some(Toggled::False))
    );
    assert_eq!(node(&mut ui, radio).role(), Role::RadioButton);
    let n = node(&mut ui, link);
    assert_eq!(n.role(), Role::Link);
    assert_eq!(n.url(), Some("https://example.com"));
    assert!(n.is_disabled());
    let menu = spawn(&mut ui, "menu_button", "File");
    assert_eq!(node(&mut ui, menu).has_popup(), Some(HasPopup::Menu));
}

#[test]
fn ranges_show_their_value_and_take_steps() {
    let mut ui = UiTestApp::new();
    let slider = spawn(&mut ui, "hslider", "");
    widgets::range::set_value(ui.registry(), slider, 40.0).unwrap();
    let progress = spawn(&mut ui, "progress_bar", "");
    let bar = spawn(&mut ui, "vscroll_bar", "");
    let spin = spawn(&mut ui, "spin_box", "");
    ui.step();
    let n = node(&mut ui, slider);
    assert_eq!(n.role(), Role::Slider);
    assert_eq!(
        (
            n.numeric_value(),
            n.min_numeric_value(),
            n.max_numeric_value()
        ),
        (Some(40.0), Some(0.0), Some(100.0))
    );
    assert_eq!(n.numeric_value_step(), Some(1.0));
    for a in [Action::Increment, Action::Decrement, Action::SetValue] {
        assert!(n.supports_action(a));
    }
    assert_eq!(node(&mut ui, progress).role(), Role::ProgressIndicator);
    assert_eq!(node(&mut ui, bar).role(), Role::ScrollBar);
    assert_eq!(node(&mut ui, spin).role(), Role::SpinButton);
}

#[test]
fn labels_and_text_fields_show_their_text() {
    let mut ui = UiTestApp::new();
    let label = spawn(&mut ui, "label", "Score: 3");
    let n = node(&mut ui, label);
    assert_eq!((n.role(), n.value()), (Role::Label, Some("Score: 3")));
    let field = spawn(&mut ui, "line_edit", "hello");
    let placeholder = ui.registry().register_blob("luna-ui::placeholder");
    ui.registry().set_blob(field, placeholder, b"Name".to_vec());
    ui.step();
    let tree = ui.a11y_tree();
    let n = tree.node(field);
    assert_eq!(n.role(), Role::TextInput);
    assert_eq!((n.value(), n.placeholder()), (Some("hello"), Some("Name")));
    assert!(n.supports_action(Action::SetValue));
    assert!(n.supports_action(Action::SetTextSelection));
    let run = &tree.nodes[&n.children()[0]];
    assert_eq!((run.role(), run.value()), (Role::TextRun, Some("hello")));
    assert_eq!(run.character_lengths(), [1, 1, 1, 1, 1]);
    ui.get_mut::<UiTextEdit>(field).secret = true;
    ui.step();
    assert_eq!(node(&mut ui, field).value(), Some("•••••"));
}

#[test]
fn rich_text_shows_its_text_without_tags_and_its_scrolling() {
    let mut ui = UiTestApp::new();
    let e = spawn(&mut ui, "rich_text_label", "[b]Bold[/b] move");
    let n = node(&mut ui, e);
    assert_eq!(
        (n.role(), n.value()),
        (Role::Label, Some("[b]Bold[/b] move"))
    );
    ui.get_mut::<UiRichText>(e).bbcode = true;
    ui.step();
    let n = node(&mut ui, e);
    assert_eq!(n.value(), Some("Bold move"));
    assert_eq!(n.scroll_y(), None, "no scrolling while the text fits");
    rich_text_append(ui.registry(), e, "\nmore\nand more\nlines").unwrap();
    ui.step();
    let n = node(&mut ui, e);
    assert_eq!(n.value(), Some("Bold move\nmore\nand more\nlines"));
    assert_eq!(n.scroll_y(), Some(0.0));
    assert!(n.scroll_y_max().unwrap() > 0.0);
    assert!(
        n.children().is_empty(),
        "the scroll bar is not read on its own"
    );
}

#[test]
fn lists_tabs_and_menus_expose_their_items() {
    let mut ui = UiTestApp::new();
    let list = spawn(&mut ui, "item_list", "");
    let a = ui.spawn("list_item", list);
    let b = ui.spawn("list_item", list);
    text::set_text(ui.registry(), a, "Apple");
    text::set_text(ui.registry(), b, "Pear");
    ui.step();
    select_item(ui.registry(), list, b, true).unwrap();
    ui.step();
    let tree = ui.a11y_tree();
    assert_eq!(tree.node(list).role(), Role::ListBox);
    let n = tree.node(b);
    assert_eq!((n.role(), n.label()), (Role::ListBoxOption, Some("Pear")));
    assert_eq!(
        (n.is_selected(), tree.node(a).is_selected()),
        (Some(true), Some(false))
    );
    assert_eq!((n.position_in_set(), n.size_of_set()), (Some(2), Some(2)));

    let bar = spawn(&mut ui, "tab_bar", "");
    let one = add_tab(ui.registry(), bar, "One").unwrap();
    let two = add_tab(ui.registry(), bar, "Two").unwrap();
    set_current_tab(ui.registry(), bar, 1).unwrap();
    ui.step();
    let tree = ui.a11y_tree();
    assert_eq!(tree.node(bar).role(), Role::TabList);
    let n = tree.node(two);
    assert_eq!(
        (n.role(), n.label(), n.is_selected()),
        (Role::Tab, Some("Two"), Some(true))
    );
    assert_eq!(tree.node(one).is_selected(), Some(false));

    let menu = luna_ui::spawn(ui.registry(), "popup_menu", None).unwrap();
    let open = widgets::menu::add_item(ui.registry(), menu, "Open", 1).unwrap();
    let wrap = widgets::menu::add_check_item(
        ui.registry(),
        menu,
        "Wrap",
        2,
        widgets::menu::CHECKABLE_CHECK_BOX,
    )
    .unwrap();
    widgets::menu::add_separator(ui.registry(), menu, "", 3).unwrap();
    popup(ui.registry(), menu, [0.0, 0.0, 100.0, 100.0]).unwrap();
    ui.step();
    let tree = ui.a11y_tree();
    assert!(tree.nodes[&WINDOW_NODE].children().contains(&node_id(menu)));
    let m = tree.node(menu);
    assert_eq!(m.role(), Role::Menu);
    assert_eq!(
        m.children(),
        [node_id(open), node_id(wrap)],
        "separators are left out"
    );
    assert_eq!(tree.node(open).role(), Role::MenuItem);
    let n = tree.node(wrap);
    assert_eq!(
        (n.role(), n.toggled()),
        (Role::MenuItemCheckBox, Some(Toggled::False))
    );
}

#[test]
fn a11y_overrides_name_describe_and_recast_a_node() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "X");
    let name = ui.registry().register_blob(a11y::A11Y_NAME);
    let desc = ui.registry().register_blob(a11y::A11Y_DESCRIPTION);
    ui.registry().set_blob(b, name, b"Close".to_vec());
    ui.registry()
        .set_blob(b, desc, b"Closes the window".to_vec());
    let region = ui.registry().intern("region").0;
    ui.registry().insert(
        b,
        (UiA11y {
            role: region,
            live: a11y::LIVE_POLITE,
        },),
    );
    ui.step();
    let n = node(&mut ui, b);
    assert_eq!(
        (n.label(), n.description()),
        (Some("Close"), Some("Closes the window"))
    );
    assert_eq!(n.role(), Role::Region);
    assert_eq!(a11y::role_of(ui.registry(), b), "region");
    let title = spawn(&mut ui, "label", "Dialog");
    a11y::set_relations(ui.registry(), b, &[(a11y::REL_LABELLED_BY, title)]);
    ui.step();
    assert_eq!(node(&mut ui, b).labelled_by(), [node_id(title)]);
}

#[test]
fn the_focus_is_the_focus_owner_or_its_current_item() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    assert_eq!(ui.a11y_tree().focus, WINDOW_NODE);
    grab_focus(ui.registry(), b).unwrap();
    ui.step();
    assert_eq!(ui.a11y_tree().focus, node_id(b));
    let list = spawn(&mut ui, "item_list", "");
    let item = ui.spawn("list_item", list);
    ui.step();
    select_item(ui.registry(), list, item, true).unwrap();
    grab_focus(ui.registry(), list).unwrap();
    ui.step();
    assert_eq!(ui.a11y_tree().focus, node_id(item));
}

// A screen reader's view.

/// Attaches a reader and returns its copy of the tree after the first frame.
fn attach(ui: &mut UiTestApp) -> A11yTree {
    services(ui).activate_a11y();
    ui.input(vec![]);
    let updates = services(ui).take_a11y_updates();
    assert_eq!(updates.len(), 1);
    let first = &updates[0];
    assert!(
        first.tree.is_some(),
        "the first update holds the whole tree"
    );
    let mut mirror = A11yTree::default();
    mirror.apply(first.clone());
    mirror
}

#[test]
fn a_reader_gets_the_whole_tree_then_only_what_changed() {
    let mut ui = UiTestApp::new();
    let a = spawn(&mut ui, "label", "one");
    let b = spawn(&mut ui, "label", "two");
    let mut mirror = attach(&mut ui);
    assert_eq!(mirror, ui.a11y_tree());

    ui.step();
    assert!(
        services(&mut ui).take_a11y_updates().is_empty(),
        "an unchanged frame sends nothing"
    );

    text::set_text(ui.registry(), b, "three");
    ui.step();
    let updates = services(&mut ui).take_a11y_updates();
    assert_eq!(updates.len(), 1);
    let ids: Vec<NodeId> = updates[0].nodes.iter().map(|n| n.0).collect();
    assert_eq!(ids, [node_id(b)], "only the changed label");
    mirror.apply(updates[0].clone());
    assert_eq!(mirror, ui.a11y_tree());

    ui.registry().despawn(a);
    let c = spawn(&mut ui, "button", "new");
    let updates = services(&mut ui).take_a11y_updates();
    for u in updates {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    assert!(mirror.get(a).is_none());
    assert_eq!(mirror.node(c).label(), Some("new"));
}

#[test]
fn shown_and_hidden_windows_join_and_leave_the_readers_tree() {
    let mut ui = UiTestApp::new();
    let w = luna_ui::spawn(ui.registry(), "window", None).unwrap();
    let inner = ui.spawn("button", w);
    text::set_text(ui.registry(), inner, "Inside");
    ui.step();
    hide_window(ui.registry(), w).unwrap();
    ui.step();
    let mut mirror = attach(&mut ui);
    assert!(
        mirror.get(w).is_none(),
        "a hidden window is not in the tree"
    );
    popup(ui.registry(), w, [10.0, 10.0, 200.0, 100.0]).unwrap();
    ui.step();
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    assert_eq!(mirror.node(inner).label(), Some("Inside"));
    hide_window(ui.registry(), w).unwrap();
    ui.step();
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    assert!(mirror.get(inner).is_none());
}

#[test]
fn a_new_request_sends_the_whole_tree_again() {
    let mut ui = UiTestApp::new();
    spawn(&mut ui, "label", "one");
    attach(&mut ui);
    services(&mut ui).activate_a11y();
    ui.input(vec![]);
    let updates = services(&mut ui).take_a11y_updates();
    assert!(updates[0].tree.is_some());
    services(&mut ui).deactivate_a11y();
    ui.input(vec![]);
    assert!(services(&mut ui).take_a11y_updates().is_empty());
}

// Actions.

fn act(ui: &mut UiTestApp, e: Entity, action: &str, data: A11yData) {
    ui.input(vec![InputEvent::Accessibility {
        node: e.to_bits(),
        action: action.into(),
        data,
    }]);
}

fn value(v: &str) -> A11yData {
    A11yData::Value { value: v.into() }
}

#[test]
fn a_click_presses_a_button_and_every_action_is_an_event() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    ui.events();
    act(&mut ui, b, "click", A11yData::None);
    let evs: Vec<(String, u32)> = ui
        .events()
        .into_iter()
        .map(|(ev, _)| (ui.kind_name(ev.kind), ev.cause))
        .filter(|(k, _)| k == "pressed" || k == "action")
        .collect();
    let a11y = events::CAUSE_ACCESSIBILITY;
    assert_eq!(evs, [("pressed".into(), a11y), ("action".into(), a11y)]);
}

#[test]
fn ranges_step_and_take_values() {
    let mut ui = UiTestApp::new();
    let slider = spawn(&mut ui, "hslider", "");
    act(&mut ui, slider, "increment", A11yData::None);
    assert_eq!(ui.get::<widgets::range::UiRange>(slider).value, 1.0);
    act(&mut ui, slider, "set_value", value("42"));
    assert_eq!(ui.get::<widgets::range::UiRange>(slider).value, 42.0);
    act(&mut ui, slider, "decrement", A11yData::None);
    assert_eq!(ui.get::<widgets::range::UiRange>(slider).value, 41.0);
}

#[test]
fn text_fields_take_values_selections_and_replacements() {
    let mut ui = UiTestApp::new();
    let field = spawn(&mut ui, "line_edit", "");
    ui.events();
    act(&mut ui, field, "set_value", value("hello world"));
    assert_eq!(text::text(ui.registry(), field), "hello world");
    assert_eq!(ui.take(&["text_changed"]), [("text_changed".into(), field)]);
    act(
        &mut ui,
        field,
        "set_text_selection",
        A11yData::Selection {
            anchor: 6,
            focus: 11,
        },
    );
    act(&mut ui, field, "replace_selected_text", value("luna"));
    assert_eq!(text::text(ui.registry(), field), "hello luna");
}

#[test]
fn focus_and_items_follow_reader_actions() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    act(&mut ui, b, "focus", A11yData::None);
    assert_eq!(focus_owner(&ui.app.registry, ui.root), Some(b));
    act(&mut ui, b, "blur", A11yData::None);
    assert_eq!(focus_owner(&ui.app.registry, ui.root), None);

    let bar = spawn(&mut ui, "tab_bar", "");
    add_tab(ui.registry(), bar, "One").unwrap();
    let two = add_tab(ui.registry(), bar, "Two").unwrap();
    ui.step();
    act(&mut ui, two, "click", A11yData::None);
    assert_eq!(current_tab(ui.registry(), bar), 1);

    let list = spawn(&mut ui, "item_list", "");
    let item = ui.spawn("list_item", list);
    ui.step();
    act(&mut ui, item, "focus", A11yData::None);
    assert_eq!(selected_items(ui.registry(), list), [item]);

    let fold = spawn(&mut ui, "foldable", "More");
    act(&mut ui, fold, "collapse", A11yData::None);
    assert!(ui.get::<UiFoldable>(fold).folded);
    act(&mut ui, fold, "expand", A11yData::None);
    assert!(!ui.get::<UiFoldable>(fold).folded);
}

#[test]
fn a_reader_reaches_nodes_that_only_take_focus_for_it() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    ui.get_mut::<UiFocus>(b).mode = FOCUS_ACCESSIBILITY;
    assert!(grab_focus(ui.registry(), b).is_err(), "no reader, no focus");
    attach(&mut ui);
    grab_focus(ui.registry(), b).unwrap();
    release_focus(ui.registry(), b);
    ui.action("ui_focus_next");
    assert_eq!(focus_owner(&ui.app.registry, ui.root), Some(b));
}

// Announcements.

#[test]
fn announcements_go_to_the_live_region_without_a_reader_and_into_the_tree_with_one() {
    let mut ui = UiTestApp::new();
    ui.step();
    services(&mut ui).take_announcements();
    a11y::announce(ui.registry(), "Saved", false);
    ui.step();
    assert_eq!(
        services(&mut ui).take_announcements(),
        [("Saved".to_string(), false)]
    );
    attach(&mut ui);
    a11y::announce(ui.registry(), "Level up", true);
    ui.step();
    let tree = ui.a11y_tree();
    let spoken = tree
        .nodes
        .values()
        .find(|n| n.value() == Some("Level up"))
        .expect("an announcer node");
    assert_eq!(
        spoken.live(),
        Some(luna_platform::accesskit::Live::Assertive)
    );
}

#[test]
fn an_announcement_already_spoken_is_not_spoken_again_when_the_module_loads() {
    let mut ui = UiTestApp::new();
    ui.step();
    a11y::announce(ui.registry(), "Saved", false);
    ui.step();
    assert_eq!(services(&mut ui).take_announcements().len(), 1);
    ui.app.reload_module(UI).unwrap();
    ui.step();
    assert_eq!(services(&mut ui).take_announcements(), []);
}

#[test]
fn focus_changes_are_announced_without_a_reader() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    services(&mut ui).take_announcements();
    grab_focus(ui.registry(), b).unwrap();
    ui.step();
    assert_eq!(
        services(&mut ui).take_announcements(),
        [("OK, button".to_string(), false)]
    );
}

// Keys that serve readers.

#[test]
fn arrows_on_a_focused_split_dragger_move_its_bar() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let s = ui.spawn("hsplit", root);
    set_size(ui.registry(), s, [500.0, 500.0], false).unwrap();
    ui.spawn("control", s);
    ui.spawn("control", s);
    ui.step();
    attach(&mut ui);
    let d = split_draggers(ui.registry(), s)[0];
    assert_eq!(node(&mut ui, d).role(), Role::Splitter);
    let before = split_offsets(ui.registry(), s)[0];
    grab_focus(ui.registry(), d).unwrap();
    ui.action("ui_right");
    assert!(split_offsets(ui.registry(), s)[0] > before);
    assert_eq!(
        focus_owner(&ui.app.registry, root),
        Some(d),
        "the arrow did not navigate"
    );
}

#[test]
fn the_keyboard_drag_key_is_used_up() {
    let mut ui = UiTestApp::new();
    let src = spawn(&mut ui, "control", "");
    ui.get_mut::<UiFocus>(src).mode = FOCUS_ALL;
    let source = UiDragSource {
        preview: None,
        kind: 0,
    };
    ui.registry().insert(src, (source,));
    let w = ui.registry();
    let action = luna_platform_module::action(w, "ui_accessibility_drag_and_drop").unwrap();
    let blob = w.register_blob(luna_platform_module::BINDINGS);
    w.set_blob(action, blob, b"F12".to_vec());
    grab_focus(ui.registry(), src).unwrap();
    let channel = unhandled_channel(ui.registry());
    let mut cursor = ui.registry().channel_cursor(channel);
    ui.key("F12", true);
    assert!(dragging(ui.registry()));
    let left = ui.registry().read_events(&mut cursor).unwrap().count();
    assert_eq!(left, 0, "the press is handled");
}

// Later widgets.

#[test]
fn a_file_dialog_names_its_fields_lists_and_entries() {
    let dir = std::env::temp_dir().join(format!("luna-a11y-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.txt"), b"a").unwrap();
    let mut ui = UiTestApp::new();
    ui.step();
    let d = luna_ui::spawn(ui.registry(), "file_dialog", None).unwrap();
    set_current_dir(ui.registry(), d, dir.to_str().unwrap()).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    let p = ui.get::<UiFileDialogParts>(d);
    let tree = ui.a11y_tree();
    let n = tree.node(d);
    assert_eq!((n.role(), n.label()), (Role::Dialog, Some("Save a File")));
    let labels = |e: Option<Entity>| -> Vec<String> {
        let ids = tree.node(e.unwrap()).labelled_by();
        ids.iter()
            .map(|id| tree.nodes[id].value().unwrap().to_string())
            .collect()
    };
    assert_eq!(labels(p.path), ["Path:"]);
    assert_eq!(labels(p.filename), ["File:"]);
    assert_eq!(labels(p.files), ["Directories & Files:"]);
    assert_eq!(labels(p.favorites), ["Favorites:"]);
    assert_eq!(labels(p.recents), ["Recent:"]);
    let up = tree.node(p.favorite_up.unwrap());
    assert_eq!(
        (up.role(), up.label()),
        (Role::Button, Some("Move the favorite up"))
    );
    let entries: Vec<(Role, Option<&str>, Option<&str>)> = tree
        .node(p.files.unwrap())
        .children()
        .iter()
        .map(|id| {
            let n = &tree.nodes[id];
            (n.role(), n.label(), n.description())
        })
        .collect();
    assert_eq!(
        entries,
        [
            (Role::ListBoxOption, Some("sub"), Some("folder")),
            (Role::ListBoxOption, Some("a.txt"), Some("file")),
        ]
    );
    ui.get_mut::<UiFileDialog>(d).file_mode = FILE_MODE_OPEN_DIR;
    ui.step();
    assert_eq!(node(&mut ui, d).label(), Some("Open a Directory"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_color_picker_shows_its_color_its_shape_and_named_controls() {
    use luna_platform::accesskit::Color;
    use luna_ui::widgets::color_picker::*;
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let p = ui.spawn("color_picker", root);
    ui.step();
    ui.step();
    let x = ui.get::<UiColorPickerParts>(p);
    let tree = ui.a11y_tree();
    let white = Color {
        red: 255,
        green: 255,
        blue: 255,
        alpha: 255,
    };
    let n = tree.node(p);
    assert_eq!((n.role(), n.color_value()), (Role::ColorWell, Some(white)));
    let main = tree.node(x.main.unwrap());
    assert_eq!(
        (main.role(), main.label(), main.value()),
        (
            Role::Group,
            Some("Saturation and value"),
            Some("saturation 0%, value 100%")
        )
    );
    let bar = tree.node(x.bar.unwrap());
    assert_eq!(
        (bar.role(), bar.label(), bar.numeric_value()),
        (Role::Slider, Some("Hue"), Some(0.0))
    );
    assert_eq!(bar.max_numeric_value(), Some(360.0));
    for i in 0..5 {
        let l = node_id(x.labels[i].unwrap());
        assert_eq!(tree.node(x.slider[i].unwrap()).labelled_by(), [l]);
        assert_eq!(tree.node(x.spin[i].unwrap()).labelled_by(), [l]);
    }
    let hex = tree.node(x.hex.unwrap());
    assert_eq!(hex.labelled_by(), [node_id(x.hex_label.unwrap())]);
    for b in [x.pick, x.shape_button, x.mode_button, x.hex_copy] {
        assert!(
            tree.node(b.unwrap()).label().is_some(),
            "every button is named"
        );
    }

    add_preset(ui.registry(), p, [1.0, 0.0, 0.0, 1.0]).unwrap();
    act(&mut ui, x.presets_toggle.unwrap(), "click", A11yData::None);
    ui.step();
    let w = &ui.app.registry;
    let swatch = w
        .descendants(p)
        .find(|&e| w.get::<UiColorSwatch>(e).is_some())
        .unwrap();
    let red = Color {
        red: 255,
        green: 0,
        blue: 0,
        alpha: 255,
    };
    let s = node(&mut ui, swatch);
    assert_eq!(
        (s.role(), s.label(), s.color_value()),
        (Role::Button, Some("Color #ff0000"), Some(red))
    );

    // A reader hears the shape follow a new colour.
    let mut mirror = attach(&mut ui);
    ui.get_mut::<UiColorPicker>(p).color = [0.0, 0.0, 1.0, 1.0];
    ui.step();
    ui.step();
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(
        mirror.node(x.main.unwrap()).value(),
        Some("saturation 100%, value 100%")
    );
    assert_eq!(mirror.node(x.bar.unwrap()).numeric_value(), Some(240.0));
}

#[test]
fn a_color_picker_button_opens_a_dialog_and_shows_its_color() {
    use luna_platform::accesskit::Color;
    use luna_ui::widgets::color_picker::UiColorPickerButton;
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "color_picker_button", "");
    ui.get_mut::<UiColorPickerButton>(b).color = [0.0, 1.0, 0.0, 1.0];
    ui.step();
    let n = node(&mut ui, b);
    assert_eq!(n.role(), Role::Button);
    assert_eq!(n.has_popup(), Some(HasPopup::Dialog));
    let green = Color {
        red: 0,
        green: 255,
        blue: 0,
        alpha: 255,
    };
    assert_eq!(n.color_value(), Some(green));
    assert_eq!(n.label(), Some("Color #00ff00"));
}

/// A graph node `title` at `x` with one label child whose slot has a port of type 1 on each
/// side; returns the node and the child.
fn graph_node(ui: &mut UiTestApp, g: Entity, title: &str, x: f32) -> (Entity, Entity) {
    let n = ui.spawn("graph_node", g);
    text::set_text(ui.registry(), n, title);
    ui.get_mut::<UiGraphElement>(n).position_offset = [x, 0.0];
    let c = ui.spawn("label", n);
    text::set_text(ui.registry(), c, "value");
    let slot = GraphSlot {
        enable_left: true,
        type_left: 1,
        enable_right: true,
        type_right: 1,
        ..GraphSlot::default()
    };
    set_graph_slot(ui.registry(), n, 0, slot).unwrap();
    (n, c)
}

/// A graph edit of 800 × 600 without its toolbar, whose port type 1 is named `Float`.
fn graph(ui: &mut UiTestApp) -> Entity {
    let g = ui.spawn("graph_edit", ui.root);
    set_size(ui.registry(), g, [800.0, 600.0], false).unwrap();
    ui.get_mut::<UiGraphEdit>(g).show_menu = false;
    set_graph_type_name(ui.registry(), g, 1, "Float").unwrap();
    g
}

#[test]
fn graph_nodes_tell_their_title_slots_ports_and_connections() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (a, a_child) = graph_node(&mut ui, g, "Add", 0.0);
    let (b, _) = graph_node(&mut ui, g, "Mul", 300.0);
    let f = ui.spawn("graph_frame", g);
    text::set_text(ui.registry(), f, "Math");
    connect_graph_nodes(ui.registry(), g, a, 0, b, 0, false).unwrap();
    set_graph_element_selected(ui.registry(), b, true).unwrap();
    ui.step();
    ui.step();
    let tree = ui.a11y_tree();
    assert_eq!(tree.node(g).role(), Role::Group);
    let n = tree.node(a);
    assert_eq!((n.role(), n.label()), (Role::Group, Some("Add")));
    assert_eq!(n.flow_to(), [node_id(b)], "a feeds b");
    assert!(n.supports_action(Action::CustomAction));
    let actions: Vec<(i32, &str)> = n
        .custom_actions()
        .iter()
        .map(|c| (c.id, &*c.description))
        .collect();
    assert_eq!(
        actions,
        [
            (0, "Edit Input Port Connection"),
            (1, "Edit Output Port Connection"),
            (2, "Follow Input Port Connection"),
            (3, "Follow Output Port Connection"),
        ]
    );
    assert_eq!(tree.node(b).is_selected(), Some(true));
    assert_eq!(tree.node(a).is_selected(), Some(false));
    assert_eq!(
        tree.node(a_child).description(),
        Some("slot 1 of 1, input port Float, output port Float")
    );
    let frame = tree.node(f);
    assert_eq!((frame.role(), frame.label()), (Role::Group, Some("Math")));
}

#[test]
fn a_reader_walks_graph_slots_and_connects_them_with_custom_actions() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (a, _) = graph_node(&mut ui, g, "Add", 0.0);
    let (b, _) = graph_node(&mut ui, g, "Mul", 300.0);
    ui.step();
    attach(&mut ui);
    grab_focus(ui.registry(), a).unwrap();
    ui.step();
    ui.action("ui_down");
    assert_eq!(
        ui.get::<UiGraphNode>(a).selected_slot,
        0,
        "slots take the arrows"
    );
    assert_eq!(
        node(&mut ui, a).description(),
        Some("slot 1 of 1, input port Float, output port Float")
    );
    ui.events();
    act(&mut ui, a, "custom_action", A11yData::Custom { id: 1 });
    assert!(ui.get::<UiGraphGesture>(g).keyboard_connecting);
    ui.get_mut::<UiGraphNode>(b).selected_slot = 0;
    act(&mut ui, b, "custom_action", A11yData::Custom { id: 0 });
    let asked = ui.take(&["connection_request"]);
    assert_eq!(asked, [("connection_request".to_string(), g)]);

    connect_graph_nodes(ui.registry(), g, a, 0, b, 0, false).unwrap();
    ui.step();
    assert_eq!(
        node(&mut ui, a).description(),
        Some("slot 1 of 1, input port Float, output port Float connected to Mul")
    );
    act(&mut ui, a, "custom_action", A11yData::Custom { id: 3 });
    assert_eq!(focus_owner(&ui.app.registry, ui.root), Some(b));
}

#[test]
fn a_video_player_tells_whether_it_plays() {
    let mut ui = UiTestApp::new();
    let p = spawn(&mut ui, "video_player", "");
    let n = node(&mut ui, p);
    assert_eq!((n.role(), n.value()), (Role::Video, Some("stopped")));
    ui.get_mut::<UiVideo>(p).playing = true;
    ui.step();
    assert_eq!(node(&mut ui, p).value(), Some("playing"));
    ui.get_mut::<UiVideo>(p).paused = true;
    ui.step();
    assert_eq!(node(&mut ui, p).value(), Some("paused"));
}

#[test]
fn a_sub_viewport_host_holds_the_root_it_shows() {
    let mut ui = UiTestApp::new();
    let h = spawn(&mut ui, "sub_viewport_container", "");
    let (root, _) = luna_ui::draw::spawn_offscreen_root(ui.registry(), [64, 64], 1.0);
    let b = ui.spawn("button", root);
    text::set_text(ui.registry(), b, "Inside");
    ui.get_mut::<UiSubViewportHost>(h).root = Some(root);
    ui.step();
    let tree = ui.a11y_tree();
    assert_eq!(tree.node(h).children(), [node_id(root)]);
    assert_eq!(tree.node(root).children(), [node_id(b)]);
    assert_eq!(tree.node(b).label(), Some("Inside"));
}

#[test]
fn text_edits_show_their_lines_and_main_caret_and_take_reader_edits() {
    use luna_ui::widgets::text_edit::{text_edit, text_edit_buffer};
    let mut ui = UiTestApp::new();
    let area = spawn(&mut ui, "text_edit", "one\ntwo");
    text_edit(ui.registry(), area, |t| t.select((0, 1), (1, 2), 0)).unwrap();
    ui.step();
    let tree = ui.a11y_tree();
    let n = tree.node(area);
    assert_eq!(n.role(), Role::MultilineTextInput);
    assert_eq!(n.value(), Some("one\ntwo"));
    assert!(n.supports_action(Action::SetValue));
    assert!(n.supports_action(Action::ReplaceSelectedText));
    let run = &tree.nodes[&n.children()[0]];
    assert_eq!((run.role(), run.value()), (Role::TextRun, Some("one\ntwo")));
    let sel = n.text_selection().unwrap();
    assert_eq!(
        (sel.anchor.character_index, sel.focus.character_index),
        (1, 6)
    );

    // A reader selects by char index across lines and types over the selection.
    act(
        &mut ui,
        area,
        "set_text_selection",
        A11yData::Selection {
            anchor: 2,
            focus: 5,
        },
    );
    let b = text_edit_buffer(ui.registry(), area).unwrap();
    assert_eq!(b.selected_text(None), "e\nt");
    act(&mut ui, area, "replace_selected_text", value("-"));
    assert_eq!(text::text(ui.registry(), area), "on-wo");
    act(&mut ui, area, "set_value", value("a\nb"));
    assert_eq!(text::text(ui.registry(), area), "a\nb");
    ui.get_mut::<UiTextEdit>(area).editable = false;
    ui.step();
    assert!(node(&mut ui, area).is_read_only());
    act(&mut ui, area, "set_value", value("no"));
    assert_eq!(text::text(ui.registry(), area), "a\nb");
}

#[test]
fn code_edits_read_as_multi_line_text_with_their_folded_lines_kept() {
    use luna_ui::widgets::code_edit::UiCodeEdit;
    use luna_ui::widgets::text_edit::text_edit;
    let mut ui = UiTestApp::new();
    let e = spawn(&mut ui, "code_edit", "if x:\n\ty\nz");
    ui.get_mut::<UiCodeEdit>(e).line_folding = true;
    ui.step();
    text_edit(ui.registry(), e, |t| t.fold_line(0)).unwrap();
    ui.step();
    let n = node(&mut ui, e);
    assert_eq!(n.role(), Role::MultilineTextInput);
    // A reader gets the whole text, folded lines too.
    assert_eq!(n.value(), Some("if x:\n\ty\nz"));
    assert!(n.supports_action(Action::SetValue));
    assert!(n.supports_action(Action::SetTextSelection));
    act(&mut ui, e, "set_value", value("a"));
    assert_eq!(text::text(ui.registry(), e), "a");
}

/// Writes blob `name` of `e`.
fn put(ui: &mut UiTestApp, e: Entity, name: &str, bytes: &[u8]) {
    let id = ui.registry().register_blob(name);
    ui.registry().set_blob(e, id, bytes.to_vec());
}

/// The entity of each of `n`'s children.
fn kids(n: &Node) -> Vec<Entity> {
    n.children()
        .iter()
        .filter_map(|&c| a11y::entity_of(c))
        .collect()
}

/// The completion options a reader gets under code edit `e`.
fn items_of(ui: &mut UiTestApp, e: Entity) -> Vec<Entity> {
    let n = node(ui, e);
    let list = a11y::entity_of(n.controls()[0]).unwrap();
    kids(&node(ui, list))
}

#[test]
fn a_code_edits_completion_is_a_list_box_its_options_selected_and_accepted_by_a_reader() {
    use luna_ui::widgets::code_edit::UiCodeEdit;
    use luna_ui::widgets::code_edit_assist::COMPLETION_OPTIONS_BLOB;
    use luna_ui::widgets::text_edit::text_edit;
    let mut ui = UiTestApp::new();
    let e = spawn(&mut ui, "code_edit", "");
    ui.get_mut::<UiCodeEdit>(e).code_completion = true;
    text_edit(ui.registry(), e, |t| t.insert_text_at_caret("i", None)).unwrap();
    input::grab_focus(ui.registry(), e).unwrap();
    ui.step();
    let mut mirror = attach(&mut ui);
    let closed = node(&mut ui, e);
    assert_eq!(closed.active_descendant(), None);
    assert!(closed.controls().is_empty());

    let options = "0\t1024\titem_0.\titem_0\n3\t1024\titem_1.\titem_1\n";
    let three = format!("{options}3\t1024\titem_2.\titem_2\n");
    put(&mut ui, e, COMPLETION_OPTIONS_BLOB, three.as_bytes());
    ui.step();
    let last = items_of(&mut ui, e)[2];
    assert_eq!(node(&mut ui, last).size_of_set(), Some(3));
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    // A new answer with fewer options: the reader's copy loses the last one.
    put(&mut ui, e, COMPLETION_OPTIONS_BLOB, options.as_bytes());
    ui.step();
    let n = node(&mut ui, e);
    assert_eq!(n.controls().len(), 1, "the editor controls its popup");
    let list = a11y::entity_of(n.controls()[0]).unwrap();
    assert!(
        kids(&n).contains(&list),
        "the popup is read inside the editor"
    );
    let l = node(&mut ui, list);
    assert_eq!(l.role(), Role::ListBox);
    let items = kids(&l);
    assert_eq!(items.len(), 2);
    let first = node(&mut ui, items[0]);
    assert_eq!(first.role(), Role::ListBoxOption);
    assert_eq!(first.label(), Some("item_0."));
    assert_eq!(first.is_selected(), Some(true));
    assert_eq!(
        (first.position_in_set(), first.size_of_set()),
        (Some(1), Some(2))
    );
    assert!(first.supports_action(Action::Click));
    assert!(first.supports_action(Action::Focus));
    assert_eq!(node(&mut ui, items[1]).is_selected(), Some(false));
    assert_eq!(n.active_descendant(), Some(node_id(items[0])));
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());

    // The code hint is the editor's description, without its parameter marks.
    put(
        &mut ui,
        e,
        widgets::code_edit_assist::CODE_HINT_BLOB,
        "f(\u{ffff}a\u{ffff}, b)".as_bytes(),
    );
    ui.step();
    assert_eq!(node(&mut ui, e).description(), Some("f(a, b)"));

    // Focus selects an option, click accepts it.
    act(&mut ui, items[1], "focus", A11yData::None);
    assert_eq!(ui.get::<UiCodeEdit>(e).completion_selected, 1);
    assert_eq!(node(&mut ui, items[1]).is_selected(), Some(true));
    assert_eq!(
        node(&mut ui, e).active_descendant(),
        Some(node_id(items[1]))
    );
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    ui.events();
    act(&mut ui, items[0], "click", A11yData::None);
    assert_eq!(text::text(ui.registry(), e), "item_0");
    let action = ui
        .events()
        .into_iter()
        .find(|(ev, _)| ui.kind_name(ev.kind) == "action")
        .map(|(ev, _)| (ev.source, ev.item, ev.cause));
    assert_eq!(
        action,
        Some((Some(e), Some(items[0]), events::CAUSE_ACCESSIBILITY))
    );
    let n = node(&mut ui, e);
    assert_eq!(n.active_descendant(), None);
    assert!(n.controls().is_empty());
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    assert!(
        mirror.get(list).is_none(),
        "the closed popup leaves the tree"
    );
}
