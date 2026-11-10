//! Rich text label interaction: link hover and click events, hint and link tooltips, selecting
//! by dragging and by double and triple clicks, copying, select all, the context menu, focus,
//! and the `luna.ui.rich_text.v1` selection entries.

use luna_ecs::Entity;
use luna_platform::{MouseButton, Services};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A BBCode rich text label at the screen's corner, 280 × 100.
fn rich(text: &str) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let e = ui.spawn("rich_text_label", root);
    ui.get_mut::<UiRichText>(e).bbcode = true;
    set_size(ui.registry(), e, [280.0, 100.0], false).unwrap();
    text::set_text(ui.registry(), e, text);
    ui.step();
    (ui, e)
}

fn selectable(text: &str) -> (UiTestApp, Entity) {
    let (mut ui, e) = rich(text);
    ui.get_mut::<UiRichText>(e).selection_enabled = true;
    ui.step();
    (ui, e)
}

/// The link events since the last call: kind and the link's text.
fn links(ui: &mut UiTestApp) -> Vec<(String, String)> {
    let evs = ui.events();
    (evs.into_iter())
        .filter_map(|(ev, payload)| {
            let kind = ui.kind_name(ev.kind);
            kind.starts_with("meta_")
                .then(|| (kind, String::from_utf8_lossy(&payload).into_owned()))
        })
        .collect()
}

fn pair(kind: &str, text: &str) -> (String, String) {
    (kind.into(), text.into())
}

fn services(ui: &mut UiTestApp) -> Services {
    luna_platform_module::services(ui.registry()).unwrap()
}

fn selection(ui: &UiTestApp, e: Entity) -> [i32; 2] {
    ui.get::<UiRichTextState>(e).selection
}

#[test]
fn links_report_hover_and_clicks_with_their_text() {
    let (mut ui, e) = rich("[url=https://luna]link[/url] plain");
    links(&mut ui);
    ui.mouse_motion([8.0, 10.0]);
    assert_eq!(
        links(&mut ui),
        vec![pair("meta_hover_started", "https://luna")]
    );
    assert!(ui.get::<UiRichTextState>(e).hovered > 0);
    assert_eq!(
        ui.get::<UiMouse>(e).cursor,
        2,
        "a pointing hand over the link"
    );
    ui.click([8.0, 10.0]);
    assert_eq!(links(&mut ui), vec![pair("meta_clicked", "https://luna")]);
    ui.mouse_motion([60.0, 10.0]);
    assert_eq!(
        links(&mut ui),
        vec![pair("meta_hover_ended", "https://luna")]
    );
    assert_eq!(ui.get::<UiRichTextState>(e).hovered, -1);
    ui.click([60.0, 10.0]);
    assert!(links(&mut ui).is_empty(), "plain text is no link");
    // Leaving the label ends the hover too.
    ui.mouse_motion([8.0, 10.0]);
    links(&mut ui);
    ui.mouse_motion([600.0, 600.0]);
    assert_eq!(
        links(&mut ui),
        vec![pair("meta_hover_ended", "https://luna")]
    );
}

#[test]
fn hints_and_link_tooltips_show_as_the_label_tooltip() {
    let (mut ui, _) =
        rich("[hint=Saying hello]hello[/hint] [url href=x tooltip=\"Go there\"]go[/url]");
    let s = settings_entity(ui.registry()).unwrap();
    ui.get_mut::<UiSettings>(s).tooltip_delay = 0.0;
    let tip = |ui: &mut UiTestApp| {
        let w = windows(ui.registry())
            .into_iter()
            .find(|&w| ui.get::<UiWindow>(w).flags & WINDOW_MOUSE_PASSTHROUGH != 0)?;
        let label = tree::children(ui.registry(), w)[0];
        let blob = ui.registry().register_blob(text::TEXT_BLOB);
        Some(String::from_utf8(ui.registry().blob(label, blob)?.to_vec()).unwrap())
    };
    ui.mouse_motion([10.0, 10.0]);
    ui.mouse_motion([11.0, 10.0]);
    ui.step();
    assert_eq!(tip(&mut ui).as_deref(), Some("Saying hello"));
    ui.mouse_motion([200.0, 80.0]);
    ui.mouse_motion([52.0, 10.0]);
    ui.mouse_motion([53.0, 10.0]);
    ui.step();
    assert_eq!(tip(&mut ui).as_deref(), Some("Go there"));
}

#[test]
fn dragging_selects_and_ui_copy_copies_the_selection() {
    let (mut ui, e) = selectable("hello brave world");
    assert_eq!(
        ui.get::<UiFocus>(e).mode,
        input::FOCUS_ALL,
        "selecting takes the focus by clicks"
    );
    ui.mouse_button([0.5, 10.0], MouseButton::Left, true);
    ui.input(vec![luna_platform::InputEvent::PointerMoved {
        x: 300.0,
        y: 10.0,
    }]);
    let s = selection(&ui, e);
    assert_eq!(
        s,
        [0, 16],
        "the whole line, Godot's last character included"
    );
    ui.mouse_button([300.0, 10.0], MouseButton::Left, false);
    assert_eq!(services(&mut ui).primary(), "hello brave world");
    ui.action("ui_copy");
    assert_eq!(services(&mut ui).clipboard(), "hello brave world");
    // A press without a drag drops the selection; a link click needs none.
    ui.click([20.0, 10.0]);
    assert_eq!(selection(&ui, e), [-1, -1]);
}

#[test]
fn a_double_click_selects_a_word_and_a_triple_click_its_paragraph() {
    let (mut ui, e) = selectable("hello brave world\nsecond line");
    let word = rich_text_read(ui.registry(), e, |_, l| l.word_at(7).unwrap()).unwrap();
    assert_eq!(word, 6..11);
    // The middle of "brave".
    let x = rich_text_read(ui.registry(), e, |d, l| {
        let drawn = l.draws(d, &luna_text::rich::View::new([280.0, 100.0]));
        drawn.glyphs.iter().find(|g| g.char == 8).unwrap().at[0]
    })
    .unwrap();
    ui.click([x, 10.0]);
    ui.mouse_button([x, 10.0], MouseButton::Left, true);
    assert_eq!(selection(&ui, e), [6, 10]);
    assert_eq!(rich_text_selected_text(ui.registry(), e).unwrap(), "brave");
    ui.mouse_button([x, 10.0], MouseButton::Left, false);
    ui.click([x, 10.0]);
    assert_eq!(selection(&ui, e), [0, 17], "the paragraph with its end");
}

#[test]
fn select_all_needs_selecting_on_and_focus_loss_deselects() {
    let (mut ui, e) = rich("one\ntwo");
    rich_text_select_all(ui.registry(), e);
    assert_eq!(selection(&ui, e), [-1, -1], "selecting is off");
    assert_eq!(ui.get::<UiFocus>(e).mode, input::FOCUS_ACCESSIBILITY);
    ui.get_mut::<UiRichText>(e).selection_enabled = true;
    ui.step();
    rich_text_select_all(ui.registry(), e);
    assert_eq!(selection(&ui, e), [0, 6]);
    assert_eq!(
        rich_text_selected_text(ui.registry(), e).unwrap(),
        "one\ntwo"
    );
    input::grab_focus(ui.registry(), e).unwrap();
    ui.step();
    ui.action("ui_text_select_all");
    let root = ui.root;
    let other = ui.spawn("button", root);
    input::grab_focus(ui.registry(), other).unwrap();
    ui.step();
    assert_eq!(selection(&ui, e), [-1, -1], "the focus left");
    ui.get_mut::<UiRichText>(e).deselect_on_focus_loss = false;
    rich_text_select_all(ui.registry(), e);
    input::grab_focus(ui.registry(), e).unwrap();
    ui.step();
    input::grab_focus(ui.registry(), other).unwrap();
    ui.step();
    assert_eq!(selection(&ui, e), [0, 6], "kept");
    ui.get_mut::<UiRichText>(e).selection_enabled = false;
    ui.step();
    assert_eq!(selection(&ui, e), [-1, -1], "selecting turned off");
}

#[test]
fn the_context_menu_copies_and_selects_all() {
    let (mut ui, e) = selectable("[b]all[/b] of it");
    ui.get_mut::<UiRichText>(e).context_menu = true;
    ui.step();
    ui.mouse_button([10.0, 10.0], MouseButton::Right, true);
    assert!(rich_text_is_menu_visible(ui.registry(), e));
    let menu = ui.get::<UiRichTextState>(e).menu.unwrap();
    let items = widgets::menu::menu_items(ui.registry(), menu);
    assert_eq!(items.len(), 2);
    // Copy without a selection copies all the text.
    luna_platform_module::services(ui.registry())
        .unwrap()
        .set_clipboard("");
    widgets::menu::activate_item(ui.registry(), menu, 0, events::CAUSE_POINTER).unwrap();
    ui.step();
    assert_eq!(services(&mut ui).clipboard(), "all of it");
    rich_text_menu_option(ui.registry(), e, RICH_MENU_SELECT_ALL).unwrap();
    assert_eq!(selection(&ui, e), [0, 8]);
}

#[test]
fn the_api_table_selects_reads_and_runs_menu_options() {
    let (mut ui, e) = selectable("table text");
    let api = ui.app.api(rich_text_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let node = RichTextNode { node: Some(e) };
    rich_text_api::select_all(&api, &mut *w, &node).unwrap();
    rich_text_api::selected_text(&api, &mut *w, &node).unwrap();
    let blob = w.register_blob(RICH_SELECTED_BLOB);
    assert_eq!(w.blob(e, blob).unwrap(), b"table text");
    rich_text_api::deselect(&api, &mut *w, &node).unwrap();
    assert_eq!(w.get::<UiRichTextState>(e).unwrap().selection, [-1, -1]);
    let copy = RichTextMenu {
        node: Some(e),
        option: RICH_MENU_COPY,
    };
    rich_text_api::menu_option(&api, &mut *w, &copy).unwrap();
    assert_eq!(
        luna_platform_module::services(w).unwrap().clipboard(),
        "table text"
    );
}
