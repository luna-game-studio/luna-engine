//! Accessibility: the AccessKit tree of the UI, its incremental updates for a screen reader,
//! a reader's actions, announcements and the live region (scenarios of the per-control table;
//! Godot has no accessibility tests).

use luna_ecs::Entity;
use luna_platform::accesskit::{Action, Node, NodeId, Role, Toggled};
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
}

#[test]
fn ranges_show_their_value_and_take_steps() {
    let mut ui = UiTestApp::new();
    let slider = spawn(&mut ui, "hslider", "");
    widgets::range::set_value(ui.registry(), slider, 40.0).unwrap();
    let progress = spawn(&mut ui, "progress_bar", "");
    let bar = spawn(&mut ui, "vscroll_bar", "");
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
fn popup_menus_expose_their_items() {
    let mut ui = UiTestApp::new();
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
            ..UiA11y::default()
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
fn the_reader_follows_the_focus_owner() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    assert_eq!(ui.a11y_tree().focus, WINDOW_NODE);
    grab_focus(ui.registry(), b).unwrap();
    ui.step();
    assert_eq!(ui.a11y_tree().focus, node_id(b));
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
fn focus_follows_reader_actions() {
    let mut ui = UiTestApp::new();
    let b = spawn(&mut ui, "button", "OK");
    act(&mut ui, b, "focus", A11yData::None);
    assert_eq!(focus_owner(&ui.app.registry, ui.root), Some(b));
    act(&mut ui, b, "blur", A11yData::None);
    assert_eq!(focus_owner(&ui.app.registry, ui.root), None);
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
fn a_custom_node_announces_its_data_defined_role_state_and_actions() {
    let mut ui = UiTestApp::new();
    let e = spawn(&mut ui, "control", "");
    let w = ui.registry();
    let name = w.intern("game.quality").0;
    let check = w.intern("check_box").0;
    let alias = w.spawn((UiA11yRole { name, role: check },));
    a11y::set_name(w, e, "Quality");
    w.insert(
        e,
        (UiA11y {
            role: name,
            state: a11y::STATE_CHECKED | a11y::STATE_EXPANDED,
            actions: a11y::ACTION_CLICK | a11y::ACTION_SET_SCROLL_OFFSET,
            ..UiA11y::default()
        },),
    );
    ui.step();
    let mut mirror = attach(&mut ui);
    let n = mirror.node(e);
    assert_eq!(n.role(), Role::CheckBox);
    assert_eq!(n.label(), Some("Quality"));
    assert_eq!(n.toggled(), Some(Toggled::True));
    assert_eq!(n.is_expanded(), Some(true));
    assert!(n.supports_action(Action::Click));
    assert!(n.supports_action(Action::SetScrollOffset));

    let switch = ui.registry().intern("check_button").0;
    ui.get_mut::<UiA11yRole>(alias).role = switch;
    ui.get_mut::<UiA11y>(e).state = a11y::STATE_UNCHECKED | a11y::STATE_COLLAPSED;
    ui.step();
    for update in services(&mut ui).take_a11y_updates() {
        mirror.apply(update);
    }
    let n = mirror.node(e);
    assert_eq!(n.role(), Role::Switch);
    assert_eq!(n.toggled(), Some(Toggled::False));
    assert_eq!(n.is_expanded(), Some(false));

    ui.events();
    act(
        &mut ui,
        e,
        "set_scroll_offset",
        A11yData::Point { x: 3.0, y: 17.0 },
    );
    let action = ui.registry().symbol("set_scroll_offset").unwrap().0;
    let received = ui.events();
    let (event, payload) = received
        .iter()
        .find(|(ev, _)| ev.source == Some(e) && ui.kind_name(ev.kind) == "action")
        .unwrap();
    assert_eq!(event.cause, events::CAUSE_ACCESSIBILITY);
    assert_eq!(event.i[0], i64::from(action));
    assert_eq!(event.f[..2], [3.0, 17.0]);
    assert!(payload.is_empty());

    ui.registry().despawn(alias);
    ui.step();
    for update in services(&mut ui).take_a11y_updates() {
        mirror.apply(update);
    }
    assert_eq!(mirror.node(e).role(), Role::GenericContainer);
    ui.step();
    assert!(services(&mut ui).take_a11y_updates().is_empty());
}
