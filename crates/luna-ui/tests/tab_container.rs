//! Godot's `test_tab_container.cpp`: pages as tabs, the current page, initialization out of a
//! tree, the header's layout, and the mouse.

use luna_ecs::{Entity, Registry};
use luna_platform::MouseButton;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A tab container under the screen root.
fn container(ui: &mut UiTestApp) -> Entity {
    let c = ui.spawn("tab_container", ui.root);
    ui.step();
    ui.events();
    c
}

/// A tab container out of any root's tree.
fn loose_container(ui: &mut UiTestApp) -> Entity {
    let c = spawn(ui.registry(), "tab_container", None).unwrap();
    ui.events();
    c
}

fn set_name(registry: &mut Registry, e: Entity, name: &str) {
    let id = registry.register_blob(NAME_BLOB);
    registry.set_blob(e, id, name.as_bytes().to_vec());
}

/// A page named `name`, not yet in any container.
fn page(ui: &mut UiTestApp, name: &str) -> Entity {
    let p = spawn(ui.registry(), "control", None).unwrap();
    set_name(ui.registry(), p, name);
    p
}

/// Adds `p` as the last page of `c` and applies it.
fn add(ui: &mut UiTestApp, c: Entity, p: Entity) {
    ui.registry().attach(p, c, None).unwrap();
    ui.step();
}

fn remove(ui: &mut UiTestApp, p: Entity) {
    ui.registry().detach(p).unwrap();
    ui.step();
}

fn signals(ui: &mut UiTestApp, src: Entity) -> (Vec<i64>, Vec<i64>) {
    let evs = ui.events();
    let of = |ui: &UiTestApp, k: &str| {
        evs.iter()
            .filter(|e| e.0.source == Some(src) && ui.kind_name(e.0.kind) == k)
            .map(|e| e.0.i[0])
            .collect::<Vec<_>>()
    };
    (of(ui, "tab_selected"), of(ui, "tab_changed"))
}

const NONE: (Vec<i64>, Vec<i64>) = (vec![], vec![]);

fn state(ui: &mut UiTestApp, c: Entity) -> (usize, i32, i32) {
    let n = tab_entities(ui.registry(), c).len();
    (
        n,
        current_tab(ui.registry(), c),
        previous_tab(ui.registry(), c),
    )
}

fn shown(ui: &mut UiTestApp, pages: &[Entity]) -> Vec<bool> {
    pages
        .iter()
        .map(|&p| ui.get::<UiCanvas>(p).visible)
        .collect()
}

fn show(ui: &mut UiTestApp, p: Entity, visible: bool) {
    ui.get_mut::<UiCanvas>(p).visible = visible;
    ui.step();
}

fn idx(ui: &mut UiTestApp, c: Entity, p: Entity) -> i32 {
    tab_idx_from_control(ui.registry(), c, p).unwrap()
}

#[test]
fn children_become_tabs_titled_with_their_names() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let (t0, t1) = (page(&mut ui, "tab0"), page(&mut ui, "tab1"));
    assert_eq!(state(&mut ui, c), (0, -1, -1));

    add(&mut ui, c, t0);
    assert_eq!(state(&mut ui, c), (1, 0, -1));
    assert_eq!(signals(&mut ui, c), (vec![0], vec![0]));
    add(&mut ui, c, t1);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);

    for (i, p) in [t0, t1].into_iter().enumerate() {
        assert_eq!(tab_control(ui.registry(), c, i as i32), Some(p));
        assert_eq!(idx(&mut ui, c, p), i as i32);
        assert_eq!(tab_title(ui.registry(), c, i as i32), format!("tab{i}"));
        let t = tab_at(ui.registry(), c, i as i32).unwrap();
        let tab = ui.get::<UiTab>(t);
        assert!(!tab.disabled && !tab.hidden);
        assert_eq!(tab.page, Some(p));
    }
}

#[test]
fn removing_children_removes_their_tabs() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    set_current_tab(ui.registry(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    ui.events();

    remove(&mut ui, t[0]);
    assert_eq!(state(&mut ui, c), (2, 0, 0));
    assert_eq!(tab_title(ui.registry(), c, 0), "tab1");
    assert_eq!(tab_title(ui.registry(), c, 1), "tab2");
    assert_eq!((idx(&mut ui, c, t[1]), idx(&mut ui, c, t[2])), (0, 1));
    assert_eq!(signals(&mut ui, c), NONE);

    remove(&mut ui, t[2]);
    assert_eq!(state(&mut ui, c), (1, 0, 0));
    assert_eq!(tab_title(ui.registry(), c, 0), "tab1");
    assert_eq!(signals(&mut ui, c), NONE);

    remove(&mut ui, t[1]);
    assert_eq!(state(&mut ui, c), (0, -1, -1));
    assert_eq!(signals(&mut ui, c), (vec![], vec![-1]));

    for &p in &t {
        add(&mut ui, c, p);
    }
    set_current_tab(ui.registry(), c, 1).unwrap();
    set_current_tab(ui.registry(), c, 2).unwrap();
    assert_eq!(state(&mut ui, c), (3, 2, 1));
    ui.events();
    remove(&mut ui, t[2]);
    assert_eq!(state(&mut ui, c), (2, 1, 1));
    assert_eq!(signals(&mut ui, c), (vec![], vec![1]));
}

#[test]
fn moving_children_moves_their_tabs() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    set_current_tab(ui.registry(), c, 1).unwrap();
    ui.events();

    ui.registry().attach(t[0], c, None).unwrap();
    ui.step();
    let order = |ui: &mut UiTestApp| t.iter().map(|&p| idx(ui, c, p)).collect::<Vec<_>>();
    assert_eq!(order(&mut ui), [2, 0, 1]);
    assert_eq!(state(&mut ui, c), (3, 0, 2));

    ui.registry().attach(t[2], c, Some(t[1])).unwrap();
    ui.step();
    assert_eq!(order(&mut ui), [2, 1, 0]);
    assert_eq!(state(&mut ui, c), (3, 1, 2));
    assert_eq!(signals(&mut ui, c), NONE);

    // Moving a tab moves its page.
    move_tab(ui.registry(), c, 0, 2).unwrap();
    assert_eq!(order(&mut ui), [1, 0, 2]);
    assert_eq!(state(&mut ui, c), (3, 0, 1));
}

#[test]
fn only_the_current_page_shows() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    assert_eq!(signals(&mut ui, c), (vec![0], vec![0]));
    assert_eq!(shown(&mut ui, &t), [true, false, false]);

    set_current_tab(ui.registry(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    ui.step();
    assert_eq!(shown(&mut ui, &t), [false, true, false]);

    set_current_tab(ui.registry(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 1, 1));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![]));

    assert!(set_current_tab(ui.registry(), c, -5).is_err());
    assert!(set_current_tab(ui.registry(), c, 5).is_err());
    assert_eq!(state(&mut ui, c), (3, 1, 1));
    assert_eq!(signals(&mut ui, c), NONE);
    ui.step();
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}

#[test]
fn showing_a_page_makes_it_current_and_hiding_the_current_page_hands_over() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    ui.events();
    assert_eq!(shown(&mut ui, &t), [true, false, false]);

    show(&mut ui, t[1], true);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);

    // The next tab.
    show(&mut ui, t[1], false);
    assert_eq!(state(&mut ui, c), (3, 2, 1));
    assert_eq!(signals(&mut ui, c), (vec![2], vec![2]));
    assert_eq!(shown(&mut ui, &t), [false, false, true]);

    // The previous tab when there is no next.
    show(&mut ui, t[2], false);
    assert_eq!(state(&mut ui, c), (3, 1, 2));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);

    // The only tab stays shown unless tabs can be deselected.
    remove(&mut ui, t[1]);
    remove(&mut ui, t[2]);
    assert_eq!(state(&mut ui, c), (1, 0, 0));
    ui.events();
    assert_eq!(shown(&mut ui, &t[..1]), [true]);
    show(&mut ui, t[0], false);
    assert_eq!(state(&mut ui, c), (1, 0, 0));
    assert_eq!(signals(&mut ui, c), NONE);
    assert_eq!(shown(&mut ui, &t[..1]), [true]);

    set_deselect_enabled(ui.registry(), c, true).unwrap();
    show(&mut ui, t[0], false);
    assert_eq!(state(&mut ui, c), (1, -1, 0));
    assert_eq!(signals(&mut ui, c), (vec![-1], vec![-1]));
    assert_eq!(shown(&mut ui, &t[..1]), [false]);
}

#[test]
fn hiding_a_tab_hides_its_page_and_hands_over_the_current_tab() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    ui.events();
    let tab = tab_at(ui.registry(), c, 0).unwrap();
    ui.get_mut::<UiTab>(tab).hidden = true;
    ui.step();
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}

/// The three named pages of the Godot tests, not yet in a container.
fn three_pages(ui: &mut UiTestApp) -> Vec<Entity> {
    ["tab0", "tab1 ", "tab2    "].map(|n| page(ui, n)).into()
}

#[test]
fn children_added_before_entering_a_tree_keep_the_first_tab_silently() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    assert_eq!(state(&mut ui, c), (0, -1, -1));
    add(&mut ui, c, t[0]);
    assert_eq!(state(&mut ui, c), (1, 0, -1));
    add(&mut ui, c, t[1]);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);
    assert_eq!(shown(&mut ui, &t[..2]), [true, false]);
}

#[test]
fn a_current_tab_set_before_the_children_applies_on_entering_a_tree() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    set_current_tab(ui.registry(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (0, -1, -1));
    for &p in &t {
        add(&mut ui, c, p);
        assert_eq!(current_tab(ui.registry(), c), 0);
    }
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);

    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}

#[test]
fn a_current_tab_set_before_the_children_past_them_is_dropped() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    set_current_tab(ui.registry(), c, 100).unwrap();
    add(&mut ui, c, t[0]);
    add(&mut ui, c, t[1]);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);
}

#[test]
fn page_visibility_before_entering_a_tree_picks_the_tab_shown_there() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    // A hidden first child shows: it is the current tab.
    ui.get_mut::<UiCanvas>(t[0]).visible = false;
    add(&mut ui, c, t[0]);
    assert_eq!(state(&mut ui, c), (1, 0, -1));
    assert_eq!(shown(&mut ui, &t[..1]), [true]);
    // A later child hides.
    add(&mut ui, c, t[1]);
    assert_eq!(shown(&mut ui, &t[..2]), [true, false]);
    // Showing it waits for the tree.
    show(&mut ui, t[1], true);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);
    assert_eq!(shown(&mut ui, &t[..2]), [true, true]);

    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (2, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t[..2]), [false, true]);
}

#[test]
fn before_entering_a_tree_the_last_of_showing_a_page_and_setting_the_tab_wins() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    for &p in &t {
        add(&mut ui, c, p);
    }
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    show(&mut ui, t[2], true);
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    assert_eq!(shown(&mut ui, &t), [true, false, true]);
    set_current_tab(ui.registry(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 0, -1));

    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}

/// A tab container under the screen root with the three named pages, laid out at its minimum
/// size, tabs not clipped.
fn three_tabs(ui: &mut UiTestApp) -> (Entity, Vec<Entity>) {
    let c = container(ui);
    let bar = container_bar(ui.registry(), c);
    ui.get_mut::<UiTabBar>(bar).clip_tabs = false;
    let t = three_pages(ui);
    for &p in &t {
        add(ui, c, p);
    }
    ui.step();
    ui.events();
    (c, t)
}

fn side_margin(ui: &mut UiTestApp, c: Entity) -> f32 {
    style::value(ui.registry(), c, style::DATA_CONSTANT, "side_margin").int() as f32
}

fn margins(ui: &mut UiTestApp, c: Entity, name: &str) -> [f32; 4] {
    let b = style::value(ui.registry(), c, style::DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| style::StyleBox::get(ui.registry(), b));
    std::array::from_fn(|i| sb.map_or(0.0, |s| s.margin(i)))
}

/// Tab `i`'s rect in the screen.
fn tab_screen_rect(ui: &mut UiTestApp, c: Entity, i: i32) -> [f32; 4] {
    let bar = container_bar(ui.registry(), c);
    let r = tab_rect(ui.registry(), c, i);
    let g = ui.get::<UiGlobal>(bar).xform;
    [g[4] + r[0], g[5] + r[1], r[2], r[3]]
}

#[test]
fn tabs_sit_next_to_each_other_after_the_side_margin() {
    let mut ui = UiTestApp::new();
    let (c, _) = three_tabs(&mut ui);
    let r: Vec<_> = (0..3).map(|i| tab_rect(ui.registry(), c, i)).collect();
    let side = side_margin(&mut ui, c);
    assert!(side > 0.0);
    assert_eq!(r[0][0], 0.0);
    assert_eq!(r[1][0], r[0][2]);
    assert_eq!(r[2][0], r[1][0] + r[1][2]);
    let bg = margins(&mut ui, c, "tabbar_background");
    assert_eq!(r[2][0] + r[2][2], ui.size(c)[0] - side - bg[0] - bg[2]);
    assert!(
        r.iter()
            .all(|x| x[2] > 0.0 && x[1] == 0.0 && x[3] == r[0][3])
    );
}

#[test]
fn the_tab_bar_sits_above_or_below_the_page() {
    let mut ui = UiTestApp::new();
    let (c, t) = three_tabs(&mut ui);
    set_size(ui.registry(), c, [400.0, 300.0], false).unwrap();
    ui.step();
    let bar = container_bar(ui.registry(), c);
    let side = side_margin(&mut ui, c);
    let bg = margins(&mut ui, c, "tabbar_background");
    let panel = margins(&mut ui, c, "panel");
    let tab_h = tab_rect(ui.registry(), c, 0)[3];
    let header = tab_h + bg[1] + bg[3];
    assert_eq!(ui.position(bar), [side + bg[0], bg[1]]);
    assert_eq!(ui.size(bar), [400.0 - side - bg[0] - bg[2], tab_h]);
    assert_eq!(ui.position(t[0]), [panel[0], header + panel[1]]);
    assert_eq!(
        ui.size(t[0]),
        [
            400.0 - panel[0] - panel[2],
            300.0 - header - panel[1] - panel[3]
        ]
    );

    ui.get_mut::<UiTabContainer>(c).tabs_position = POSITION_BOTTOM;
    ui.step();
    assert_eq!(ui.position(bar), [side + bg[0], 300.0 - header + bg[1]]);
    assert_eq!(ui.position(t[0]), [panel[0], panel[1]]);
    assert_eq!(
        ui.size(t[0]),
        [
            400.0 - panel[0] - panel[2],
            300.0 - header - panel[1] - panel[3]
        ]
    );

    ui.get_mut::<UiTabContainer>(c).tabs_position = POSITION_TOP;
    ui.step();
    assert_eq!(ui.position(bar), [side + bg[0], bg[1]]);
    assert_eq!(ui.position(t[0]), [panel[0], header + panel[1]]);

    // Without the bar the page fills the panel.
    ui.get_mut::<UiTabContainer>(c).tabs_visible = false;
    ui.step();
    assert!(!ui.get::<UiCanvas>(bar).visible);
    assert_eq!(ui.position(t[0]), [panel[0], panel[1]]);
}

#[test]
fn the_minimum_size_holds_the_bar_and_the_largest_page() {
    let mut ui = UiTestApp::new();
    let (c, t) = three_tabs(&mut ui);
    let bar = container_bar(ui.registry(), c);
    ui.place(t[0]).min_size = [500.0, 200.0];
    ui.place(t[1]).min_size = [700.0, 400.0];
    ui.step();
    let side = side_margin(&mut ui, c);
    let bg = margins(&mut ui, c, "tabbar_background");
    let panel = margins(&mut ui, c, "panel");
    let bar_min = ui.get::<UiMeasure>(bar).min;
    let header = bar_min[1] + bg[1] + bg[3];
    // Hidden pages do not count unless asked.
    let width = (bar_min[0] + bg[0] + bg[2] + side).max(500.0 + panel[0] + panel[2]);
    assert_eq!(
        ui.get::<UiMeasure>(c).min,
        [width, header + 200.0 + panel[1] + panel[3]]
    );
    ui.get_mut::<UiTabContainer>(c).use_hidden_tabs_for_min_size = true;
    ui.step();
    assert_eq!(
        ui.get::<UiMeasure>(c).min,
        [
            700.0 + panel[0] + panel[2],
            header + 400.0 + panel[1] + panel[3]
        ]
    );
}

#[test]
fn the_container_forwards_its_tab_theme_items_to_its_bar() {
    let mut ui = UiTestApp::new();
    let (c, _) = three_tabs(&mut ui);
    let bar = container_bar(ui.registry(), c);
    style::set_override(
        ui.registry(),
        c,
        "icon_separation",
        style::ThemeValue::Constant(17),
    )
    .unwrap();
    style::set_override(
        ui.registry(),
        c,
        "font_size",
        style::ThemeValue::FontSize(30),
    )
    .unwrap();
    ui.step();
    let v = |ui: &mut UiTestApp, dt, n| style::value(ui.registry(), bar, dt, n);
    assert_eq!(v(&mut ui, style::DATA_CONSTANT, "h_separation").int(), 17);
    assert_eq!(v(&mut ui, style::DATA_FONT_SIZE, "font_size").int(), 30);
}

#[test]
fn pressing_a_tab_selects_its_page_and_the_container_reports_it() {
    let mut ui = UiTestApp::new();
    let (c, t) = three_tabs(&mut ui);
    let r = tab_screen_rect(&mut ui, c, 1);
    ui.mouse_button([r[0], r[1]], MouseButton::Left, true);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    let evs = ui.events();
    let from_c: Vec<_> = evs
        .iter()
        .filter(|e| e.0.source == Some(c))
        .map(|e| (ui.kind_name(e.0.kind), e.0.i[0], e.0.item))
        .filter(|(k, _, _)| k.starts_with("tab_") && k != "tab_hovered")
        .collect();
    let p = Some(t[1]);
    assert_eq!(
        from_c,
        [
            ("tab_selected".to_string(), 1, p),
            ("tab_changed".to_string(), 1, p),
            ("tab_clicked".to_string(), 1, p)
        ]
    );
    ui.mouse_button([r[0], r[1]], MouseButton::Left, false);
    ui.step();
    assert_eq!(shown(&mut ui, &t), [false, true, false]);

    // Outside the tabs: nothing.
    ui.mouse_button([0.0, 0.0], MouseButton::Left, true);
    ui.mouse_button([0.0, 0.0], MouseButton::Left, false);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), NONE);
}

fn drag(ui: &mut UiTestApp, from: [f32; 2], via: &[[f32; 2]], to: [f32; 2]) -> bool {
    ui.mouse_button(from, MouseButton::Left, true);
    for &v in via {
        ui.mouse_motion(v);
    }
    ui.mouse_motion(to);
    let dragging = dragging(ui.registry());
    ui.mouse_button(to, MouseButton::Left, false);
    assert!(!luna_ui::dragging(ui.registry()));
    dragging
}

fn at(r: [f32; 4]) -> [f32; 2] {
    [r[0], r[1]]
}

#[test]
fn dragging_a_tab_moves_its_page_only_when_enabled() {
    let mut ui = UiTestApp::new();
    let (c, t) = three_tabs(&mut ui);
    let r: Vec<_> = (0..3).map(|i| tab_screen_rect(&mut ui, c, i)).collect();
    let order = |ui: &mut UiTestApp| t.iter().map(|&p| idx(ui, c, p)).collect::<Vec<_>>();

    assert!(!drag(&mut ui, at(r[0]), &[], at(r[1])));
    assert_eq!(order(&mut ui), [0, 1, 2]);

    ui.get_mut::<UiTabContainer>(c).drag_to_rearrange = true;
    assert!(drag(&mut ui, at(r[0]), &[at(r[1])], at(r[0])));
    assert_eq!(order(&mut ui), [0, 1, 2]);
    ui.events();

    assert!(drag(
        &mut ui,
        at(r[0]),
        &[],
        [r[1][0] + r[1][2] / 2.0 + 1.0, r[1][1]]
    ));
    assert_eq!(order(&mut ui), [1, 0, 2]);
    assert_eq!(current_tab(ui.registry(), c), 1);
    let evs = ui.events();
    let names: Vec<_> = evs
        .iter()
        .filter(|e| e.0.source == Some(c))
        .map(|e| (ui.kind_name(e.0.kind), e.0.i[0]))
        .collect();
    assert!(
        names.contains(&("active_tab_rearranged".into(), 1)),
        "{names:?}"
    );
    assert!(!names.iter().any(|(k, _)| k == "tab_changed"), "{names:?}");
    ui.step();
    assert_eq!(shown(&mut ui, &t), [true, false, false]);

    let r: Vec<_> = (0..3).map(|i| tab_screen_rect(&mut ui, c, i)).collect();
    assert!(drag(&mut ui, at(r[2]), &[], at(r[0])));
    assert_eq!(order(&mut ui), [2, 1, 0]);
    assert_eq!(current_tab(ui.registry(), c), 0);
}

#[test]
fn dragging_a_tab_to_another_container_moves_its_page_there() {
    let mut ui = UiTestApp::new();
    let (c, t) = three_tabs(&mut ui);
    let target = container(&mut ui);
    let dst_bar = container_bar(ui.registry(), target);
    ui.get_mut::<UiTabBar>(dst_bar).clip_tabs = false;
    let other = page(&mut ui, "other_tab0");
    add(&mut ui, target, other);
    let size = ui.size(c);
    set_position(ui.registry(), target, size, false).unwrap();
    ui.step();
    let src_bar = container_bar(ui.registry(), c);
    ui.get_mut::<UiTabContainer>(c).drag_to_rearrange = true;
    ui.get_mut::<UiTabBar>(src_bar).rearrange_group = 1;
    let tr = tab_screen_rect(&mut ui, target, 0);
    let after_first = [tr[0] + tr[2] / 2.0 + 1.0, tr[1]];
    let first = |ui: &mut UiTestApp| at(tab_screen_rect(ui, c, 0));
    let counts = |ui: &mut UiTestApp| {
        (
            tab_entities(ui.registry(), c).len(),
            tab_entities(ui.registry(), target).len(),
        )
    };
    let via = |p: [f32; 2]| [[p[0] + 20.0, p[1]]];

    let f = first(&mut ui);
    assert!(drag(&mut ui, f, &via(f), after_first));
    assert_eq!(counts(&mut ui), (3, 1));
    ui.get_mut::<UiTabContainer>(target).drag_to_rearrange = true;
    ui.get_mut::<UiTabBar>(src_bar).rearrange_group = -1;
    assert!(drag(&mut ui, f, &via(f), after_first));
    assert_eq!(counts(&mut ui), (3, 1));
    ui.get_mut::<UiTabBar>(src_bar).rearrange_group = 1;
    ui.get_mut::<UiTabBar>(dst_bar).rearrange_group = 2;
    assert!(drag(&mut ui, f, &via(f), after_first));
    assert_eq!(counts(&mut ui), (3, 1));

    ui.get_mut::<UiTabBar>(dst_bar).rearrange_group = 1;
    ui.events();
    assert!(drag(&mut ui, f, &via(f), after_first));
    assert_eq!(counts(&mut ui), (2, 2));
    assert_eq!(pages(ui.registry(), c), [t[1], t[2]]);
    assert_eq!(pages(ui.registry(), target), [other, t[0]]);
    assert_eq!(current_tab(ui.registry(), c), 0);
    assert_eq!(current_tab(ui.registry(), target), 1);
    assert_eq!(tab_title(ui.registry(), target, 1), "tab0");
    let (_, changed) = signals(&mut ui, c);
    assert_eq!(changed, [0]);
    ui.step();
    assert_eq!(
        shown(&mut ui, &[t[1], t[2], other, t[0]]),
        [true, false, false, true]
    );

    let start = at(tab_screen_rect(&mut ui, target, 0));
    let f = first(&mut ui);
    assert!(drag(&mut ui, f, &via(f), start));
    assert_eq!(counts(&mut ui), (1, 3));
    assert_eq!(pages(ui.registry(), c), [t[2]]);
    assert_eq!(pages(ui.registry(), target), [t[1], other, t[0]]);
    assert_eq!(current_tab(ui.registry(), c), 0);
    assert_eq!(current_tab(ui.registry(), target), 0);
}

#[test]
fn the_menu_button_shows_with_a_popup_and_opens_it() {
    let mut ui = UiTestApp::new();
    let (c, _) = three_tabs(&mut ui);
    set_size(ui.registry(), c, [400.0, 300.0], false).unwrap();
    ui.step();
    let bar = container_bar(ui.registry(), c);
    let full = ui.size(bar)[0];
    let popup = spawn(ui.registry(), "popup", None).unwrap();
    ui.get_mut::<UiTabContainer>(c).popup = Some(popup);
    ui.step();
    ui.step();
    let w = ui.registry();
    let part = w.symbol(MENU_BUTTON_PART).unwrap().0;
    let menu = tree::children(w, c)
        .into_iter()
        .find(|&k| w.get::<UiPart>(k).is_some_and(|p| p.part == part))
        .expect("a menu button");
    assert!(ui.get::<UiCanvas>(menu).visible);
    let m = ui.size(menu);
    assert!(m[0] > 0.0);
    assert_eq!(ui.size(bar)[0], full - m[0]);
    let g = ui.get::<UiGlobal>(menu).xform;
    ui.events();
    ui.click([g[4] + m[0] / 2.0, g[5] + m[1] / 2.0]);
    let kinds: Vec<_> = ui
        .events()
        .iter()
        .filter(|e| e.0.source == Some(c))
        .map(|e| ui.kind_name(e.0.kind))
        .collect();
    assert!(
        kinds.contains(&"pre_popup_pressed".to_string()),
        "{kinds:?}"
    );
    assert!(overlay::is_shown(ui.registry(), popup));
}

/// The renderer on the null backend and the UI module, 400² logical pixels.
fn drawing_app() -> luna_app::App {
    use luna_renderer::{Backend, RendererConfig, RendererModule, Target};
    let mut app = luna_app::App::new();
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

/// The rects of the drawn style boxes, back to front.
fn boxes(app: &mut luna_app::App) -> Vec<[f32; 4]> {
    use luna_renderer::{PrimKind, UiDrawData};
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let boxes = prims.filter(|p| p.kind_flags & 0xff == PrimKind::StyleBox as u32);
    boxes.map(|p| p.rect).collect()
}

#[test]
fn the_panel_and_the_tabs_are_drawn_with_the_current_tab_last() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let c = spawn(&mut app.registry, "tab_container", Some(root)).unwrap();
    for name in ["first", "second"] {
        let p = spawn(&mut app.registry, "control", Some(c)).unwrap();
        set_name(&mut app.registry, p, name);
    }
    set_size(&mut app.registry, c, [300.0, 200.0], false).unwrap();
    app.update();
    set_current_tab(&mut app.registry, c, 1).unwrap();
    app.update();
    let bar = container_bar(&mut app.registry, c);
    // Drawn rects are in each node's own space.
    let t0 = tab_rect(&mut app.registry, c, 0);
    let t1 = tab_rect(&mut app.registry, c, 1);
    let header = app.registry.get::<UiRect>(bar).unwrap().size[1];
    let drawn = boxes(&mut app);
    let at = |r: [f32; 4]| drawn.iter().position(|&d| d == r);
    let panel = at([0.0, header, 300.0, 200.0 - header]);
    assert!(panel.is_some(), "{drawn:?}");
    let (a, b) = (at(t0).expect("tab 0 drawn"), at(t1).expect("tab 1 drawn"));
    assert!(a < b, "the current tab is drawn last: {drawn:?}");
    assert!(panel < Some(a), "{drawn:?}");
}
