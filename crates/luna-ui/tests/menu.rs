//! Popup menus, menu buttons and menu bars: item rows, keyboard and pointer navigation,
//! activation and hiding, submenus with their timer and safe rect, type-to-search,
//! press-drag-release, accelerators and the `luna.ui.menu.v1` table.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::button::UiPressable;
use luna_ui::widgets::menu::*;
use luna_ui::widgets::menu_button::*;
use luna_ui::*;

/// The (source, item, i0, i1) of each unread event of `kind`, oldest first; other events
/// stay unread.
fn got(ui: &mut UiTestApp, kind: &str) -> Vec<(Entity, Option<Entity>, i64, i64)> {
    let mut out = vec![];
    for ev in ui.events() {
        if ui.kind_name(ev.0.kind) == kind {
            out.push((ev.0.source.unwrap(), ev.0.item, ev.0.i[0], ev.0.i[1]));
        }
    }
    out
}

/// The centre of node `e` in screen units.
fn centre(ui: &UiTestApp, e: Entity) -> [f32; 2] {
    let g = ui.get::<UiGlobal>(e);
    let s = ui.size(e);
    [g.xform[4] + s[0] / 2.0, g.xform[5] + s[1] / 2.0]
}

/// A popup menu with items `texts` (ids 10, 11, …), shown at (100, 100).
fn menu(ui: &mut UiTestApp, texts: &[&str]) -> (Entity, Vec<Entity>) {
    let m = spawn(ui.registry(), "popup_menu", None).unwrap();
    let items = texts
        .iter()
        .enumerate()
        .map(|(i, t)| add_item(ui.registry(), m, t, 10 + i as i64).unwrap())
        .collect();
    ui.step();
    ui.get_mut::<UiWindow>(m).position = [100.0, 100.0];
    menu_api_open(ui, m);
    (m, items)
}

fn menu_api_open(ui: &mut UiTestApp, m: Entity) {
    let api = ui.app.api(menu_api::NAME).unwrap();
    menu_api::show_popup(&api, &mut ui.app.registry, &MenuNode { node: Some(m) }).unwrap();
    ui.step();
}

fn text_width(ui: &UiTestApp, item: Entity) -> f32 {
    let label = tree::children(&ui.app.registry, item)[0];
    ui.get::<UiMeasure>(label).min[0]
}

#[test]
fn items_stack_in_rows_of_their_height_and_the_separation_inside_the_panel() {
    let mut ui = UiTestApp::new();
    let (m, items) = menu(&mut ui, &["Open", "Save as"]);
    let menu = Menu::of(ui.registry(), m);
    let [l, t, r, b] = menu.panel;
    let row = ui.size(items[0])[1];
    // The default theme's v_separation is 4; a row is the item's height plus it.
    assert_eq!(ui.size(items[1])[1], row);
    assert_eq!(ui.position(items[0]), [l, t]);
    assert_eq!(ui.position(items[1]), [l, t + row]);
    let win = ui.get::<UiWindow>(m);
    // item_start_padding 2 and item_end_padding 2 around the widest text, and the compact
    // gutter: the 16 px check icon and h_separation 4, kept even without check items.
    let text = text_width(&ui, items[0]).max(text_width(&ui, items[1]));
    assert_eq!(
        win.size,
        [
            l + r + 2.0 + 16.0 + 4.0 + text + 2.0,
            (t + b + 2.0 * row).ceil()
        ]
    );
    assert_eq!(ui.size(items[0])[0], win.size[0] - l - r);
    assert!(row > 16.0, "{row}");
    // Without check items the text starts after the padding and h_separation only.
    let label = tree::children(&ui.app.registry, items[0])[0];
    assert_eq!(ui.position(label)[0], 2.0 + 4.0);

    // A check item fills the reserved gutter: the width stays, the text moves past the box.
    add_check_item(ui.registry(), m, "Wrap", 20, CHECKABLE_CHECK_BOX).unwrap();
    ui.step();
    assert_eq!(ui.get::<UiWindow>(m).size[0], win.size[0]);
    assert_eq!(ui.position(label)[0], 2.0 + 16.0 + 4.0);
}

#[test]
fn arrows_skip_disabled_items_and_separators_and_wrap() {
    let mut ui = UiTestApp::new();
    let (m, items) = menu(&mut ui, &["A", "B"]);
    ui.get_mut::<UiMenuItem>(items[1]).disabled = true;
    add_separator(ui.registry(), m, "", -1).unwrap();
    add_item(ui.registry(), m, "C", 30).unwrap();
    ui.step();
    ui.events();
    ui.action("ui_down");
    assert_eq!(focused_item(ui.registry(), m), Some(0));
    ui.action("ui_down");
    assert_eq!(focused_item(ui.registry(), m), Some(3));
    ui.action("ui_down");
    assert_eq!(focused_item(ui.registry(), m), Some(0));
    ui.action("ui_up");
    assert_eq!(focused_item(ui.registry(), m), Some(3));
    let focused: Vec<i64> = got(&mut ui, "id_focused").iter().map(|e| e.2).collect();
    assert_eq!(focused, vec![10, 30, 10, 30]);

    ui.action("ui_accept");
    assert!(!is_shown(ui.registry(), m));
    let c = ui_item(&ui, m, 3);
    assert_eq!(got(&mut ui, "id_pressed"), vec![(m, Some(c), 30, 3)]);
}

fn ui_item(ui: &UiTestApp, m: Entity, x: usize) -> Entity {
    menu_items(&ui.app.registry, m)[x]
}

#[test]
fn clicking_an_item_hides_the_menu_then_emits_id_pressed() {
    let mut ui = UiTestApp::new();
    let (m, items) = menu(&mut ui, &["A", "B"]);
    ui.events();
    let at = centre(&ui, items[1]);
    ui.mouse_motion(at);
    assert_eq!(focused_item(ui.registry(), m), Some(1));
    ui.click(at);
    assert!(!is_shown(ui.registry(), m));
    assert_eq!(
        ui.take(&["popup_hidden", "id_pressed"]),
        vec![("popup_hidden".into(), m), ("id_pressed".into(), m)]
    );
}

#[test]
fn checkable_items_keep_the_menu_open_when_asked_and_activation_leaves_check_state() {
    let mut ui = UiTestApp::new();
    let m = spawn(ui.registry(), "popup_menu", None).unwrap();
    let c = add_check_item(ui.registry(), m, "Wrap", -1, CHECKABLE_CHECK_BOX).unwrap();
    ui.get_mut::<UiMenu>(m).hide_on_checkable_item_selection = false;
    ui.step();
    menu_api_open(&mut ui, m);
    let at = centre(&ui, c);
    ui.click(at);
    assert!(is_shown(ui.registry(), m));
    assert!(!ui.get::<UiMenuItem>(c).checked);
    assert_eq!(got(&mut ui, "id_pressed").len(), 1);
    toggle_item(ui.registry(), c);
    assert!(ui.get::<UiMenuItem>(c).checked);
}

#[test]
fn a_release_outside_every_item_closes_the_menu() {
    let mut ui = UiTestApp::new();
    let (m, _) = menu(&mut ui, &["A"]);
    ui.click([10.0, 10.0]);
    ui.step();
    assert!(!is_shown(ui.registry(), m));
    assert!(got(&mut ui, "id_pressed").is_empty());
}

#[test]
fn typing_highlights_the_next_item_starting_with_the_text() {
    let mut ui = UiTestApp::new();
    let (m, _) = menu(&mut ui, &["Apple", "Banana", "Blueberry", "Cherry"]);
    ui.events();
    ui.key("b", true);
    assert_eq!(focused_item(ui.registry(), m), Some(1));
    ui.key("b", false);
    ui.key("l", true);
    assert_eq!(focused_item(ui.registry(), m), Some(2));
    assert_eq!(got(&mut ui, "id_focused").len(), 2);
}

/// A menu at (100, 100) whose item 1 opens a submenu with items `X`, `Y`.
fn with_submenu(ui: &mut UiTestApp) -> (Entity, Entity, Entity) {
    let m = spawn(ui.registry(), "popup_menu", None).unwrap();
    let sub = spawn(ui.registry(), "popup_menu", None).unwrap();
    add_item(ui.registry(), sub, "X", 1).unwrap();
    add_item(ui.registry(), sub, "Y", 2).unwrap();
    add_item(ui.registry(), m, "Open", -1).unwrap();
    let item = add_submenu_item(ui.registry(), m, "Recent", sub, -1).unwrap();
    add_item(ui.registry(), m, "Quit", -1).unwrap();
    ui.get_mut::<UiMenu>(m).submenu_popup_delay = 0.1;
    ui.step();
    ui.get_mut::<UiWindow>(m).position = [100.0, 100.0];
    menu_api_open(ui, m);
    (m, item, sub)
}

#[test]
fn resting_on_a_submenu_item_opens_the_submenu_beside_it_after_the_delay() {
    let mut ui = UiTestApp::new();
    let (m, item, sub) = with_submenu(&mut ui);
    ui.mouse_motion(centre(&ui, item));
    ui.input(vec![]);
    assert!(!is_shown(ui.registry(), sub), "the delay runs");
    std::thread::sleep(std::time::Duration::from_millis(120));
    ui.input(vec![]);
    assert!(is_shown(ui.registry(), sub));
    let parent = ui.get::<UiWindow>(m);
    let win = ui.get::<UiWindow>(sub);
    assert_eq!(win.position[0], parent.position[0] + parent.size[0]);
    let panel_top = Menu::of(ui.registry(), sub).panel[1];
    let item_top = ui.position(item)[1];
    assert_eq!(win.position[1], parent.position[1] + item_top - panel_top);
    assert_eq!(
        popup_safe_rect(ui.registry(), sub),
        [
            parent.position[0],
            parent.position[1],
            parent.size[0],
            parent.size[1]
        ]
    );
    assert_eq!(parent_menu(ui.registry(), sub), Some(m));
    // The parent keeps its item lit while the submenu is open.
    assert_eq!(ui.get::<UiMenuState>(m).active_submenu, 1);

    // Pointing back at the parent keeps the submenu: the pointer is in its safe rect.
    let quit = menu_items(ui.registry(), m)[2];
    ui.mouse_motion(centre(&ui, item));
    ui.step();
    assert!(is_shown(ui.registry(), sub));
    let _ = quit;
}

#[test]
fn keys_open_and_close_submenus_and_activation_closes_the_chain() {
    let mut ui = UiTestApp::new();
    let (m, _, sub) = with_submenu(&mut ui);
    ui.action("ui_down");
    ui.action("ui_down");
    assert_eq!(focused_item(ui.registry(), m), Some(1));
    ui.action("ui_right");
    assert!(is_shown(ui.registry(), sub));
    assert_eq!(
        focused_item(ui.registry(), sub),
        Some(0),
        "opened by keyboard"
    );
    assert_eq!(focused_window(ui.registry()), Some(sub));
    ui.action("ui_left");
    ui.step();
    assert!(!is_shown(ui.registry(), sub));
    assert!(is_shown(ui.registry(), m));
    ui.action("ui_accept");
    assert!(is_shown(ui.registry(), sub));
    ui.events();
    ui.action("ui_down");
    ui.action("ui_accept");
    ui.step();
    assert!(!is_shown(ui.registry(), sub));
    assert!(!is_shown(ui.registry(), m));
    let pressed = got(&mut ui, "id_pressed");
    assert_eq!(pressed.len(), 1);
    assert_eq!((pressed[0].0, pressed[0].2, pressed[0].3), (sub, 2, 1));
}

#[test]
fn a_menu_button_pops_its_menu_below_it_and_reads_pressed_while_it_shows() {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("menu_button", ui.root);
    text::set_text(ui.registry(), b, "File");
    set_position(ui.registry(), b, [40.0, 20.0], false).unwrap();
    let p = button_popup(ui.registry(), b).unwrap();
    add_item(ui.registry(), p, "New", -1).unwrap();
    ui.step();
    ui.events();
    let size = ui.size(b);
    ui.click(centre(&ui, b));
    assert!(is_shown(ui.registry(), p));
    assert_eq!(ui.get::<UiWindow>(p).position, [40.0, 20.0 + size[1]]);
    assert!(ui.get::<UiPressable>(b).pressed);
    assert_eq!(
        ui.take(&["about_to_popup", "toggled", "pressed"]),
        vec![
            ("toggled".into(), b),
            ("about_to_popup".into(), b),
            ("about_to_popup".into(), p),
            ("pressed".into(), b),
        ]
    );
    // Clicking it again closes the menu.
    ui.click(centre(&ui, b));
    ui.step();
    assert!(!is_shown(ui.registry(), p));
    assert!(!ui.get::<UiPressable>(b).pressed);
}

#[test]
fn press_drag_release_activates_once_the_grab_is_old_enough() {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("menu_button", ui.root);
    text::set_text(ui.registry(), b, "File");
    set_position(ui.registry(), b, [40.0, 20.0], false).unwrap();
    let p = button_popup(ui.registry(), b).unwrap();
    let item = add_item(ui.registry(), p, "New", 7).unwrap();
    ui.step();
    let at = centre(&ui, b);
    ui.mouse_button(at, luna_platform::MouseButton::Left, true);
    ui.step();
    let over = centre(&ui, item);
    ui.mouse_motion(over);
    ui.events();
    // Released at once over an item: the opening click does not pick it.
    ui.mouse_button(over, luna_platform::MouseButton::Left, false);
    assert!(is_shown(ui.registry(), p));
    assert!(got(&mut ui, "id_pressed").is_empty());

    // Pressed again on the item and released: a plain click picks it.
    ui.click(over);
    assert!(!is_shown(ui.registry(), p));
    assert_eq!(got(&mut ui, "id_pressed").len(), 1);

    // Opened and dragged with the button held long enough, the release picks.
    ui.mouse_button(at, luna_platform::MouseButton::Left, true);
    ui.step();
    ui.mouse_motion(over);
    std::thread::sleep(std::time::Duration::from_millis(420));
    ui.mouse_button(over, luna_platform::MouseButton::Left, false);
    assert!(!is_shown(ui.registry(), p));
    let pressed = got(&mut ui, "id_pressed");
    assert_eq!(pressed.len(), 1);
    assert_eq!(pressed[0].2, 7);
}

#[test]
fn an_accelerator_shows_on_its_item_and_its_key_activates_the_closed_menu_item() {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("menu_button", ui.root);
    let p = button_popup(ui.registry(), b).unwrap();
    let save = add_item(ui.registry(), p, "Save", 5).unwrap();
    let accel = ui.registry().intern("ctrl+s").0;
    ui.get_mut::<UiMenuItem>(save).accel = accel;
    ui.step();
    let label = tree::children(&ui.app.registry, save)[1];
    assert_eq!(text::text(ui.registry(), label), "Ctrl+S");
    ui.events();
    ui.key("ctrl+s", true);
    let pressed = got(&mut ui, "id_pressed");
    assert_eq!(pressed.len(), 1);
    assert_eq!((pressed[0].0, pressed[0].2), (p, 5));

    ui.get_mut::<UiMenuButton>(b).disable_shortcuts = true;
    ui.key("ctrl+s", false);
    ui.key("ctrl+s", true);
    assert!(got(&mut ui, "id_pressed").is_empty());
}

#[test]
fn a_menu_bar_lays_its_menus_in_a_row_switches_on_hover_and_steps_with_arrows() {
    let mut ui = UiTestApp::new();
    let bar = ui.spawn("menu_bar", ui.root);
    let file = menu_bar_add_menu(ui.registry(), bar, "File").unwrap();
    let edit = menu_bar_add_menu(ui.registry(), bar, "Edit").unwrap();
    for b in [file, edit] {
        let p = button_popup(ui.registry(), b).unwrap();
        add_item(ui.registry(), p, "Item", -1).unwrap();
    }
    ui.step();
    assert_eq!(menu_bar_menus(ui.registry(), bar), vec![file, edit]);
    // h_separation 4 between the menus.
    assert_eq!(
        ui.position(edit)[0],
        ui.position(file)[0] + ui.size(file)[0] + 4.0
    );
    let (pf, pe) = (
        button_popup(ui.registry(), file).unwrap(),
        button_popup(ui.registry(), edit).unwrap(),
    );
    ui.click(centre(&ui, file));
    assert!(is_shown(ui.registry(), pf));
    assert!(ui.get::<UiWindow>(pf).size[0] >= ui.size(file)[0]);
    ui.mouse_motion(centre(&ui, edit));
    ui.step();
    assert!(!is_shown(ui.registry(), pf));
    assert!(is_shown(ui.registry(), pe));
    ui.action("ui_right");
    ui.step();
    assert!(is_shown(ui.registry(), pf));
    assert!(!is_shown(ui.registry(), pe));
    assert_eq!(focused_item(ui.registry(), pf), Some(0));
}

#[test]
fn a_menu_owned_by_a_despawned_button_goes_with_it() {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("menu_button", ui.root);
    let p = button_popup(ui.registry(), b).unwrap();
    ui.step();
    ui.registry().despawn(b);
    ui.step();
    assert!(!ui.app.registry.contains(p));
}

#[test]
fn the_api_table_activates_highlights_pops_up_and_selects() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    let mut ui = UiTestApp::new();
    let (m, _) = menu(&mut ui, &["A", "B"]);
    let api = ui.app.api(menu_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let index = |index| MenuIndex {
        menu: Some(m),
        index,
    };
    menu_api::set_focused_item(&api, &mut *w, &index(1)).unwrap();
    assert_eq!(focused_item(w, m), Some(1));
    assert_eq!(
        menu_api::set_focused_item(&api, &mut *w, &index(5)).err(),
        Some(INVALID)
    );
    menu_api::activate_item(&api, &mut *w, &index(0)).unwrap();
    assert!(!is_shown(w, m));

    let b = spawn(w, "option_button", Some(ui.root)).unwrap();
    option_add_item(w, b, "One", None, -1).unwrap();
    option_add_item(w, b, "Two", None, -1).unwrap();
    let select = OptionSelect {
        node: Some(b),
        index: 1,
    };
    menu_api::option_select(&api, &mut *w, &select).unwrap();
    assert_eq!(w.get::<UiOptionButton>(b).unwrap().selected, 1);
    let not = OptionSelect {
        node: Some(m),
        index: 0,
    };
    assert_eq!(
        menu_api::option_select(&api, &mut *w, &not).err(),
        Some(NOT_FOUND)
    );
    menu_api::show_popup(&api, &mut *w, &MenuNode { node: Some(b) }).unwrap();
    let p = button_popup(w, b).unwrap();
    assert!(is_shown(w, p));
    assert_eq!(focused_item(w, p), Some(1));
    let pressed = ui.take(&["id_pressed"]);
    assert_eq!(pressed, vec![("id_pressed".to_string(), m)]);
}

#[test]
fn stopping_over_the_parent_strip_below_the_item_closes_the_submenu_after_a_moment() {
    let mut ui = UiTestApp::new();
    let (m, item, sub) = with_submenu(&mut ui);
    ui.mouse_motion(centre(&ui, item));
    std::thread::sleep(std::time::Duration::from_millis(120));
    ui.input(vec![]);
    assert!(is_shown(ui.registry(), sub));
    let quit = menu_items(ui.registry(), m)[2];
    ui.mouse_motion(centre(&ui, quit));
    ui.step();
    assert!(is_shown(ui.registry(), sub), "closing is suspended first");
    std::thread::sleep(std::time::Duration::from_millis(550));
    ui.input(vec![]);
    ui.step();
    assert!(!is_shown(ui.registry(), sub));
    assert!(is_shown(ui.registry(), m));
}

/// The renderer on the null backend and the UI module, 400² logical pixels.
fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 400,
            height: 400,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [400.0; 2], 1.0);
    app
}

/// The rects of the style boxes root `root` draws, back to front.
fn boxes(app: &App, root: Entity) -> Vec<[f32; 4]> {
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let boxes = prims.filter(|p| p.kind_flags & 0xff == PrimKind::StyleBox as u32);
    boxes.map(|p| p.rect).collect()
}

#[test]
fn the_panel_and_the_highlighted_row_draw_their_style_boxes() {
    let mut app = drawing_app();
    let m = spawn(&mut app.registry, "popup_menu", None).unwrap();
    add_item(&mut app.registry, m, "One", -1).unwrap();
    add_item(&mut app.registry, m, "Two", -1).unwrap();
    app.update();
    open_menu_for_test(&mut app, m);
    let size = app.registry.get::<UiWindow>(m).unwrap().size;
    let row = app
        .registry
        .get::<UiRect>(menu_items(&app.registry, m)[1])
        .unwrap()
        .size;
    assert_eq!(boxes(&app, m), vec![[0.0, 0.0, size[0], size[1]]]);
    set_focused_item(&mut app.registry, m, Some(1)).unwrap();
    app.update();
    assert_eq!(
        boxes(&app, m),
        vec![[0.0, 0.0, size[0], size[1]], [0.0, 0.0, row[0], row[1]]]
    );
}

fn open_menu_for_test(app: &mut App, m: Entity) {
    let api = app.api(menu_api::NAME).unwrap();
    menu_api::show_popup(&api, &mut app.registry, &MenuNode { node: Some(m) }).unwrap();
    app.update();
}
