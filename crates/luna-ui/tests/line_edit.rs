//! Line edits: edit mode, typing, the selection and caret, undo, max length, IME
//! compositions, the clipboard, the context menu, the clear button and drawing (Godot's
//! LineEdit behaviour).

use luna_app::App;
use luna_ecs::Entity;
use luna_platform::{Ime, InputEvent, MouseButton, Services};
use luna_renderer::{Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::line_edit::*;
use luna_ui::*;

/// A 200 × 30 line edit at (10, 10) on a stepped harness with no unread events.
fn field() -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let e = ui.spawn("line_edit", root);
    set_position(ui.registry(), e, [10.0, 10.0], false).unwrap();
    set_size(ui.registry(), e, [200.0, 30.0], false).unwrap();
    ui.step();
    ui.events();
    (ui, e)
}

/// A field in edit mode holding `text`, the caret at its end, no unread events.
fn editing(text: &str) -> (UiTestApp, Entity) {
    let (mut ui, e) = field();
    ui.click([20.0, 25.0]);
    ui.text(text);
    ui.events();
    (ui, e)
}

fn text_of(ui: &mut UiTestApp, e: Entity) -> String {
    text::text(ui.registry(), e)
}

fn te(ui: &UiTestApp, e: Entity) -> UiTextEdit {
    ui.get::<UiTextEdit>(e)
}

const FIELD_EVENTS: [&str; 4] = [
    "text_changed",
    "text_submitted",
    "text_change_rejected",
    "editing_toggled",
];

/// The unread field events as (kind, payload text or `i0` for `editing_toggled`), in order.
fn sent(ui: &mut UiTestApp) -> Vec<(String, String)> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, payload)| {
            let kind = ui.kind_name(ev.kind);
            let what = if kind == "editing_toggled" {
                ev.i[0].to_string()
            } else {
                String::from_utf8_lossy(&payload).into_owned()
            };
            (kind, what)
        })
        .filter(|(k, _)| FIELD_EVENTS.contains(&k.as_str()))
        .collect()
}

fn ev(kind: &str, what: &str) -> (String, String) {
    (kind.to_string(), what.to_string())
}

fn services(ui: &mut UiTestApp) -> Services {
    luna_platform_module::services(ui.registry()).unwrap()
}

#[test]
fn a_line_edit_starts_editable_empty_and_focusable() {
    let (mut ui, e) = field();
    let t = te(&ui, e);
    assert!(t.editable && !t.editing && !t.secret);
    assert_eq!(t.max_length, 0);
    assert_eq!(t.caret, 0);
    assert!(t.context_menu && t.shortcut_keys && t.selecting && t.middle_mouse_paste);
    assert_eq!(ui.get::<UiFocus>(e).mode, FOCUS_ALL);
    assert_eq!(ui.get::<UiMouse>(e).filter, MOUSE_STOP);
    assert_eq!(text_of(&mut ui, e), "");
}

#[test]
fn text_written_from_outside_puts_the_caret_at_the_start_and_emits_nothing() {
    let (mut ui, e) = editing("hello");
    assert_eq!(te(&ui, e).caret, 5);
    text::set_text(ui.registry(), e, "replaced");
    ui.step();
    assert_eq!(te(&ui, e).caret, 0);
    assert_eq!(sent(&mut ui), vec![]);
}

#[test]
fn a_click_focuses_and_starts_edit_mode_and_typing_changes_the_text() {
    let (mut ui, e) = field();
    ui.click([20.0, 25.0]);
    assert!(te(&ui, e).editing);
    assert_eq!(sent(&mut ui), vec![ev("editing_toggled", "1")]);
    ui.text("ab");
    assert_eq!(text_of(&mut ui, e), "ab");
    assert_eq!(te(&ui, e).caret, 2);
    assert_eq!(sent(&mut ui), vec![ev("text_changed", "ab")]);
}

#[test]
fn enter_submits_then_leaves_edit_mode_keeping_the_focus() {
    let (mut ui, e) = editing("go");
    ui.action("ui_text_submit");
    assert_eq!(
        sent(&mut ui),
        vec![ev("text_submitted", "go"), ev("editing_toggled", "0")]
    );
    assert!(!te(&ui, e).editing);
    assert_ne!(ui.state(e) & STATE_FOCUSED, 0);
    // Enter on the focused field edits again.
    ui.action("ui_text_submit");
    assert!(te(&ui, e).editing);
    assert_eq!(sent(&mut ui), vec![ev("editing_toggled", "1")]);
}

#[test]
fn keep_editing_on_submit_stays_in_edit_mode() {
    let (mut ui, e) = editing("go");
    ui.get_mut::<UiLineEdit>(e).keep_editing_on_submit = true;
    ui.action("ui_text_submit");
    assert_eq!(sent(&mut ui), vec![ev("text_submitted", "go")]);
    assert!(te(&ui, e).editing);
}

#[test]
fn focus_loss_ends_edit_mode() {
    let (mut ui, e) = editing("x");
    let root = ui.root;
    let other = ui.spawn("button", root);
    grab_focus(ui.registry(), other).unwrap();
    ui.step();
    assert!(!te(&ui, e).editing);
    assert_eq!(sent(&mut ui), vec![ev("editing_toggled", "0")]);
}

#[test]
fn a_resized_field_starts_its_scroll_over_and_keeps_the_caret_in_view() {
    let (mut ui, e) = editing(&"w".repeat(40));
    let root = ui.root;
    let other = ui.spawn("button", root);
    grab_focus(ui.registry(), other).unwrap();
    ui.step();
    assert!(!te(&ui, e).editing);
    let scroll = |ui: &UiTestApp| ui.get::<UiLineEdit>(e).scroll;
    let text_left = |ui: &mut UiTestApp| {
        let label = tree::children(ui.registry(), e)
            .into_iter()
            .flat_map(|c| tree::children(ui.registry(), c))
            .next()
            .expect("the text part");
        ui.get::<UiPlace>(label).offsets[0]
    };
    let narrow = scroll(&ui);
    assert!(narrow < 0.0, "the caret at the end scrolls the text");
    assert_eq!(text_left(&mut ui), narrow);
    // The field places its text from the rect of the last layout.
    set_size(ui.registry(), e, [2000.0, 30.0], false).unwrap();
    ui.step();
    ui.step();
    assert_eq!(scroll(&ui), 0.0);
    assert_eq!(text_left(&mut ui), 0.0);
    set_size(ui.registry(), e, [200.0, 30.0], false).unwrap();
    ui.step();
    ui.step();
    assert_eq!(scroll(&ui), narrow);
    assert_eq!(text_left(&mut ui), narrow);
}

#[test]
fn text_past_the_max_length_is_rejected_and_reported() {
    let (mut ui, e) = editing("");
    ui.get_mut::<UiTextEdit>(e).max_length = 3;
    ui.text("abcde");
    assert_eq!(text_of(&mut ui, e), "abc");
    assert_eq!(
        sent(&mut ui),
        vec![ev("text_change_rejected", "de"), ev("text_changed", "abc")]
    );
}

#[test]
fn caret_moves_step_by_grapheme_and_backspace_by_char_unless_composite() {
    let (mut ui, e) = editing("ae\u{301}b");
    ui.action("ui_text_caret_left");
    ui.action("ui_text_caret_left");
    assert_eq!(te(&ui, e).caret, 1, "e and its accent are one step");
    ui.action("ui_text_caret_right");
    ui.action("ui_text_backspace");
    assert_eq!(
        text_of(&mut ui, e),
        "aeb",
        "backspace takes the accent alone"
    );
    assert_eq!(sent(&mut ui), vec![ev("text_changed", "aeb")]);
    text::set_text(ui.registry(), e, "ae\u{301}b");
    ui.get_mut::<UiTextEdit>(e).backspace_composite = true;
    ui.step();
    set_caret_column(ui.registry(), e, 3);
    ui.action("ui_text_backspace");
    assert_eq!(text_of(&mut ui, e), "ab");
    assert_eq!(te(&ui, e).caret, 1);
}

#[test]
fn select_follows_godots_rules() {
    let (mut ui, e) = editing("hello");
    let w = ui.registry();
    select(w, e, 1, 3);
    assert_eq!(selected_text(w, e), "el");
    select(w, e, 2, -1);
    assert_eq!(selected_text(w, e), "llo");
    select(w, e, 3, 3);
    assert_eq!(selected_text(w, e), "llo", "an empty range changes nothing");
    select(w, e, 0, 0);
    assert_eq!(selected_text(w, e), "");
    select_all(w, e);
    assert_eq!(selected_text(w, e), "hello");
    assert_eq!(ui.get::<UiTextEdit>(e).selection, [0, 5]);
}

#[test]
fn typing_replaces_the_selection() {
    let (mut ui, e) = editing("hello");
    // The caret stays where it was: past the selection, it moves back by the deleted text.
    set_caret_column(ui.registry(), e, 4);
    select(ui.registry(), e, 1, 4);
    ui.text("ipp");
    assert_eq!(text_of(&mut ui, e), "hippo");
}

#[test]
fn undo_and_redo_step_through_edits() {
    let (mut ui, e) = editing("ab");
    ui.text("c");
    ui.events();
    ui.action("ui_undo");
    assert_eq!(text_of(&mut ui, e), "ab");
    assert_eq!(sent(&mut ui), vec![ev("text_changed", "ab")]);
    ui.action("ui_redo");
    assert_eq!(text_of(&mut ui, e), "abc");
    assert!(has_undo(ui.registry(), e));
}

#[test]
fn copy_cut_and_paste_go_through_the_clipboard() {
    let (mut ui, e) = editing("hello");
    select(ui.registry(), e, 0, 2);
    ui.action("ui_cut");
    assert_eq!(services(&mut ui).clipboard(), "he");
    assert_eq!(text_of(&mut ui, e), "llo");
    ui.action("ui_text_caret_line_end");
    ui.action("ui_paste");
    assert_eq!(text_of(&mut ui, e), "llohe");
    select_all(ui.registry(), e);
    ui.get_mut::<UiTextEdit>(e).secret = true;
    services(&mut ui).set_clipboard("kept");
    ui.action("ui_copy");
    assert_eq!(
        services(&mut ui).clipboard(),
        "kept",
        "secret text is not copied"
    );
}

#[test]
fn a_field_that_is_not_editable_ignores_typing_and_does_not_edit() {
    let (mut ui, e) = field();
    text::set_text(ui.registry(), e, "fixed");
    ui.get_mut::<UiTextEdit>(e).editable = false;
    ui.click([20.0, 25.0]);
    ui.text("x");
    assert_eq!(text_of(&mut ui, e), "fixed");
    assert!(!te(&ui, e).editing);
}

#[test]
fn an_ime_composition_shows_at_the_caret_and_commits_into_the_text() {
    let (mut ui, e) = editing("ab");
    ui.action("ui_text_caret_left");
    let preedit = Ime::Preedit {
        text: "かな".into(),
        cursor: Some((3, 3)),
    };
    ui.input(vec![InputEvent::Ime(Ime::Start), InputEvent::Ime(preedit)]);
    assert_eq!(ime_text(ui.registry(), e), ("かな".to_string(), [1, 0]));
    assert_eq!(text_of(&mut ui, e), "ab", "the composition is not text yet");
    let commit = Ime::Commit {
        text: "仮名".into(),
    };
    ui.input(vec![InputEvent::Ime(Ime::End), InputEvent::Ime(commit)]);
    assert_eq!(text_of(&mut ui, e), "a仮名b");
    assert_eq!(ime_text(ui.registry(), e).0, "");
    assert_eq!(sent(&mut ui), vec![ev("text_changed", "a仮名b")]);
}

#[test]
fn edit_mode_asks_for_the_ime_and_leaving_it_releases_it() {
    let (mut ui, e) = field();
    ui.click([20.0, 25.0]);
    assert!(services(&mut ui).ime().is_some());
    unedit(ui.registry(), e);
    assert!(services(&mut ui).ime().is_none());
}

#[test]
fn a_middle_click_pastes_the_primary_selection() {
    let (mut ui, e) = editing("ab");
    services(&mut ui).set_primary("XY");
    ui.mouse_button([100.0, 25.0], MouseButton::Middle, true);
    ui.mouse_button([100.0, 25.0], MouseButton::Middle, false);
    assert_eq!(text_of(&mut ui, e), "abXY");
}

#[test]
fn a_double_click_selects_a_word_and_a_drag_extends_the_selection() {
    let (mut ui, e) = editing("one two");
    // Past the text: the caret goes to the end.
    ui.click([190.0, 25.0]);
    ui.click([190.0, 25.0]);
    assert_eq!(selected_text(ui.registry(), e), "two");
    ui.mouse_button([12.0, 25.0], MouseButton::Left, true);
    ui.mouse_motion([190.0, 25.0]);
    ui.mouse_button([190.0, 25.0], MouseButton::Left, false);
    assert_eq!(selected_text(ui.registry(), e), "one two");
}

#[test]
fn placeholder_and_secret_text_show_in_the_text_part_only() {
    let (mut ui, e) = field();
    let id = ui.registry().register_blob(PLACEHOLDER_BLOB);
    ui.registry().set_blob(e, id, b"name".to_vec());
    ui.step();
    let label = tree::children(ui.registry(), e)
        .into_iter()
        .flat_map(|c| tree::children(ui.registry(), c))
        .next()
        .expect("the text part");
    assert_eq!(text_of(&mut ui, label), "name");
    ui.get_mut::<UiTextEdit>(e).secret = true;
    text::set_text(ui.registry(), e, "pw");
    ui.step();
    assert_eq!(text_of(&mut ui, label), "••");
    assert_eq!(text_of(&mut ui, e), "pw");
}

#[test]
fn the_clear_button_empties_the_field() {
    let (mut ui, e) = editing("abc");
    ui.get_mut::<UiLineEdit>(e).clear_button = true;
    ui.step();
    // The clear icon sits at the right end.
    ui.click([205.0, 25.0]);
    assert_eq!(text_of(&mut ui, e), "");
    assert_eq!(sent(&mut ui), vec![ev("text_changed", "")]);
}

#[test]
fn the_context_menu_offers_the_actions_and_disables_what_cannot_run() {
    let (mut ui, e) = editing("abc");
    ui.mouse_button([30.0, 25.0], MouseButton::Right, true);
    ui.mouse_button([30.0, 25.0], MouseButton::Right, false);
    assert!(is_menu_visible(ui.registry(), e));
    let menu = te(&ui, e).menu.unwrap();
    let items: Vec<Entity> = widgets::menu::menu_items(ui.registry(), menu)
        .into_iter()
        .filter(|&i| !ui.get::<widgets::menu::UiMenuItem>(i).separator)
        .collect();
    let names: Vec<String> = items
        .iter()
        .map(|&b| text::shown(ui.registry(), b))
        .collect();
    assert_eq!(
        names,
        [
            "Cut",
            "Copy",
            "Paste",
            "Select All",
            "Clear",
            "Undo",
            "Redo"
        ]
    );
    let disabled =
        |ui: &UiTestApp, i: usize| ui.get::<widgets::menu::UiMenuItem>(items[i]).disabled;
    assert!(!disabled(&ui, 5), "undo has a step");
    assert!(disabled(&ui, 6), "redo has none");

    // Select All, chosen with a click, closes the menu.
    ui.step();
    // Menu nodes are laid out in screen units.
    let g = ui.get::<UiGlobal>(items[3]).xform;
    let s = ui.size(items[3]);
    let at = [g[4] + s[0] / 2.0, g[5] + s[1] / 2.0];
    ui.click(at);
    assert_eq!(selected_text(ui.registry(), e), "abc");
    assert!(!is_menu_visible(ui.registry(), e));
}

#[test]
fn menu_options_run_from_code() {
    let (mut ui, e) = editing("abc");
    select_all(ui.registry(), e);
    menu_option(ui.registry(), e, MENU_COPY);
    assert_eq!(services(&mut ui).clipboard(), "abc");
    menu_option(ui.registry(), e, MENU_CLEAR);
    assert_eq!(text_of(&mut ui, e), "");
    menu_option(ui.registry(), e, MENU_PASTE);
    assert_eq!(text_of(&mut ui, e), "abc");
}

#[test]
fn the_minimum_fits_the_box_and_a_character_width() {
    let (mut ui, e) = field();
    let min = ui.get::<UiMeasure>(e).min;
    assert!(min[0] > 0.0 && min[1] > 0.0);
    ui.get_mut::<UiLineEdit>(e).expand_to_text_length = true;
    text::set_text(ui.registry(), e, "w".repeat(80));
    ui.step();
    assert!(ui.get::<UiMeasure>(e).min[0] > min[0] * 2.0);
}

#[test]
fn the_api_table_selects_edits_and_runs_menu_options() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    let (mut ui, e) = editing("hello");
    let api = ui.app.api(line_edit_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let sel = LineEditSelect {
        node: Some(e),
        from: 1,
        to: -1,
    };
    line_edit_api::select(&api, &mut *w, &sel).unwrap();
    assert_eq!(selected_text(w, e), "ello");
    let menu = |option| LineEditMenu {
        node: Some(e),
        option,
    };
    line_edit_api::menu_option(&api, &mut *w, &menu(MENU_SELECT_ALL)).unwrap();
    assert_eq!(selected_text(w, e), "hello");
    let bad = line_edit_api::menu_option(&api, &mut *w, &menu(99));
    assert_eq!(bad.err(), Some(INVALID));
    let off = LineEditEdit {
        node: Some(e),
        edit: 0,
    };
    line_edit_api::edit(&api, &mut *w, &off).unwrap();
    assert!(!w.get::<UiTextEdit>(e).unwrap().editing);
    let root = ui.root;
    let missing = LineEditEdit {
        node: Some(root),
        edit: 1,
    };
    let w = &mut ui.app.registry;
    assert_eq!(
        line_edit_api::edit(&api, &mut *w, &missing).err(),
        Some(NOT_FOUND)
    );
}

/// The renderer on the null backend and the UI module, 300 × 100 logical pixels.
fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 300,
            height: 100,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [300.0, 100.0], 1.0);
    app
}

fn prims(app: &mut App, kind: PrimKind) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let of = prims.filter(|p| p.kind_flags & 0xff == kind as u32);
    of.map(|p| p.rect).collect()
}

#[test]
fn the_box_the_selection_and_the_caret_are_drawn() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, "line_edit", Some(root)).unwrap();
    set_size(&mut app.registry, e, [200.0, 40.0], false).unwrap();
    text::set_text(&mut app.registry, e, "hello");
    app.update();
    let boxes = prims(&mut app, PrimKind::StyleBox);
    assert_eq!(boxes.first(), Some(&[0.0, 0.0, 200.0, 40.0]));
    let rects_before = prims(&mut app, PrimKind::Box).len();
    grab_focus(&mut app.registry, e).unwrap();
    select(&mut app.registry, e, 0, 2);
    app.update();
    // The selection and the caret.
    assert_eq!(prims(&mut app, PrimKind::Box).len(), rects_before + 2);
}

#[test]
fn an_edit_can_tell_cancel_from_a_commit_on_focus_loss() {
    let (mut ui, field) = editing("discard");
    ui.action("ui_cancel");
    let finished = ui
        .events()
        .into_iter()
        .find(|(ev, _)| ev.source == Some(field) && ui.kind_name(ev.kind) == "editing_toggled")
        .unwrap()
        .0;
    assert_eq!(finished.i, [0, 1]);

    ui.action("ui_text_submit");
    ui.text("commit");
    ui.events();
    let root = ui.root;
    let button = ui.spawn("button", root);
    grab_focus(ui.registry(), button).unwrap();
    ui.step();
    let finished = ui
        .events()
        .into_iter()
        .find(|(ev, _)| ev.source == Some(field) && ui.kind_name(ev.kind) == "editing_toggled")
        .unwrap()
        .0;
    assert_eq!(finished.i, [0, 0]);
}
