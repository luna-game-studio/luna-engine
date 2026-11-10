//! Godot's `test_foldable_container.cpp`: a panel that folds to its title bar, title-bar
//! controls, accordion groups, and the events folding sends.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::testing::UiTestApp;
use luna_ui::text::{TEXT_DIR_AUTO, set_text};
use luna_ui::*;

/// A foldable container titled `title` under the screen root.
fn foldable(ui: &mut UiTestApp, title: &str) -> Entity {
    let f = ui.spawn("foldable", ui.root);
    set_text(ui.registry(), f, title);
    f
}

#[test]
fn a_foldable_container_starts_expanded_untitled_focusable_and_stopping_the_mouse() {
    let mut ui = UiTestApp::new();
    let f = ui.spawn("foldable", ui.root);
    ui.step();
    let s = ui.get::<UiFoldable>(f);
    assert!(!s.folded);
    assert_eq!(text::text(ui.registry(), f), "");
    assert_eq!(s.title_alignment, text::ALIGN_LEFT);
    assert_eq!(s.title_position, TITLE_TOP);
    assert_eq!(s.title_text_direction, TEXT_DIR_AUTO);
    assert_eq!(s.title_overrun, text::OVERRUN_NO_TRIMMING);
    assert_eq!(s.group, None);
    assert_eq!(ui.get::<UiFocus>(f).mode, FOCUS_ALL);
    assert_eq!(ui.get::<UiMouse>(f).filter, MOUSE_STOP);
}

#[test]
fn folding_hides_the_content_and_shrinks_the_minimum_to_the_title_bar() {
    let mut ui = UiTestApp::new();
    let f = foldable(&mut ui, "Section");
    let child = ui.spawn("control", f);
    ui.place(child).min_size = [120.0, 80.0];
    set_size(ui.registry(), f, [200.0, 200.0], false).unwrap();
    ui.step();
    let expanded = ui.get::<UiMeasure>(f).min;
    assert!(ui.get::<UiCanvas>(child).visible);

    fold_foldable(ui.registry(), f).unwrap();
    ui.step();
    assert!(ui.get::<UiFoldable>(f).folded);
    assert!(!ui.get::<UiCanvas>(child).visible);
    assert!(ui.get::<UiMeasure>(f).min[1] < expanded[1]);

    expand_foldable(ui.registry(), f).unwrap();
    ui.step();
    assert!(!ui.get::<UiFoldable>(f).folded);
    assert!(ui.get::<UiCanvas>(child).visible);

    set_folded(ui.registry(), f, true).unwrap();
    ui.step();
    assert!(ui.get::<UiFoldable>(f).folded);
    set_folded(ui.registry(), f, false).unwrap();
    ui.step();
    assert!(!ui.get::<UiFoldable>(f).folded);
}

#[test]
fn the_content_sits_in_the_panel_below_the_title_bar_and_the_minimum_adds_them() {
    let mut ui = UiTestApp::new();
    let f = foldable(&mut ui, "Section");
    let child = ui.spawn("control", f);
    ui.place(child).min_size = [120.0, 80.0];
    ui.step();
    let s = ui.get::<UiFoldable>(f);
    let title = Foldable::of(ui.registry(), f, &s).title;
    // The default theme's panel has 4 px content margins; the title bar holds the text and the
    // arrow inside the title box's margins.
    assert!(title[1] > 16.0, "{title:?}");
    assert_eq!(ui.get::<UiMeasure>(f).min, [128.0, 88.0 + title[1]]);
    assert_eq!(ui.position(child), [4.0, title[1] + 4.0]);
    assert_eq!(ui.size(child), [120.0, 80.0]);
}

#[test]
fn title_bar_controls_follow_the_title_bar_and_leave_without_a_parent() {
    let mut ui = UiTestApp::new();
    let f = foldable(&mut ui, "Section");
    let content = ui.spawn("control", f);
    ui.place(content).min_size = [40.0, 40.0];
    let control = ui.spawn("control", ui.root);
    ui.place(control).min_size = [30.0, 20.0];
    add_title_bar_control(ui.registry(), f, control).unwrap();
    set_size(ui.registry(), f, [200.0, 140.0], false).unwrap();
    ui.step();
    assert_eq!(tree::parent(ui.registry(), control), Some(f));
    assert_eq!(title_bar_controls(ui.registry(), f), vec![control]);
    let (top_control, top_content) = (ui.position(control)[1], ui.position(content)[1]);
    // At the right end of the title bar, at its minimum size.
    assert_eq!(ui.size(control), [30.0, 20.0]);
    assert_eq!(ui.position(control)[0], 200.0 - 4.0 - 30.0);

    ui.get_mut::<UiFoldable>(f).title_position = TITLE_BOTTOM;
    ui.step();
    assert!(ui.position(control)[1] > top_control);
    assert!(ui.position(content)[1] < top_content);

    remove_title_bar_control(ui.registry(), f, control).unwrap();
    assert_eq!(ui.registry().parent(control), None);
    assert!(remove_title_bar_control(ui.registry(), f, control).is_err());
}

#[test]
fn a_group_keeps_one_container_expanded_unless_it_allows_folding_all() {
    let mut ui = UiTestApp::new();
    let group = ui.registry().spawn((UiFoldableGroup::default(),));
    let a = foldable(&mut ui, "A");
    let b = foldable(&mut ui, "B");
    set_folded(ui.registry(), a, true).unwrap();
    set_folded(ui.registry(), b, true).unwrap();
    set_foldable_group(ui.registry(), a, Some(group)).unwrap();
    set_foldable_group(ui.registry(), b, Some(group)).unwrap();
    ui.step();
    let folded = |ui: &UiTestApp, e| ui.get::<UiFoldable>(e).folded;
    assert!(!folded(&ui, a), "the first member expands when nothing is");
    assert!(folded(&ui, b));
    assert_eq!(foldable_group_expanded(ui.registry(), group), Some(a));
    assert_eq!(foldable_group_containers(ui.registry(), group), vec![a, b]);

    set_folded(ui.registry(), b, false).unwrap();
    ui.step();
    assert!(folded(&ui, a));
    assert!(!folded(&ui, b));
    assert_eq!(foldable_group_expanded(ui.registry(), group), Some(b));

    set_folded(ui.registry(), b, true).unwrap();
    ui.step();
    assert!(!folded(&ui, b), "the expanded member cannot fold");

    set_allow_folding_all(ui.registry(), group, true).unwrap();
    set_folded(ui.registry(), b, true).unwrap();
    ui.step();
    assert!(folded(&ui, b));
    assert_eq!(foldable_group_expanded(ui.registry(), group), None);

    set_allow_folding_all(ui.registry(), group, false).unwrap();
    assert_eq!(foldable_group_expanded(ui.registry(), group), Some(a));
}

/// The unread events: kind, source, item, `i0` and cause name.
fn sent(ui: &mut UiTestApp) -> Vec<(String, Entity, Option<Entity>, i64, &'static str)> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(e, _)| {
            let cause = events::CAUSES[e.cause as usize];
            (
                ui.kind_name(e.kind),
                e.source.unwrap(),
                e.item,
                e.i[0],
                cause,
            )
        })
        .filter(|e| e.0 == "folding_changed" || e.0 == "expanded")
        .collect()
}

#[test]
fn fold_and_expand_always_report_the_state_and_a_group_announces_its_new_member_first() {
    let mut ui = UiTestApp::new();
    let group = ui.registry().spawn((UiFoldableGroup::default(),));
    let a = foldable(&mut ui, "A");
    let b = foldable(&mut ui, "B");
    set_foldable_group(ui.registry(), a, Some(group)).unwrap();
    set_foldable_group(ui.registry(), b, Some(group)).unwrap();
    ui.step();
    assert!(sent(&mut ui).is_empty(), "joining a group emits nothing");

    expand_foldable(ui.registry(), b).unwrap();
    assert_eq!(
        sent(&mut ui),
        vec![
            ("expanded".into(), group, Some(b), 0, "api"),
            ("folding_changed".into(), b, None, 0, "api"),
        ],
        "the member folded on the way says nothing"
    );
    assert!(ui.get::<UiFoldable>(a).folded);

    fold_foldable(ui.registry(), b).unwrap();
    assert_eq!(
        sent(&mut ui),
        vec![("folding_changed".into(), b, None, 0, "api")],
        "a refused fold still reports the state"
    );
    set_folded(ui.registry(), a, false).unwrap();
    assert_eq!(
        sent(&mut ui),
        vec![("expanded".into(), group, Some(a), 0, "api")]
    );
}

#[test]
fn a_left_press_on_the_title_bar_toggles_and_a_folded_container_lets_the_rest_through() {
    let mut ui = UiTestApp::new();
    let behind = ui.spawn("control", ui.root);
    set_size(ui.registry(), behind, [300.0, 300.0], false).unwrap();
    let f = foldable(&mut ui, "Section");
    set_size(ui.registry(), f, [200.0, 200.0], false).unwrap();
    ui.step();
    ui.events();
    assert_eq!(find_control(ui.registry(), [10.0, 150.0]), Some(f));

    ui.click([10.0, 150.0]);
    assert!(
        !ui.get::<UiFoldable>(f).folded,
        "a press below the title bar does nothing"
    );
    ui.click([10.0, 5.0]);
    assert!(ui.get::<UiFoldable>(f).folded);
    assert_eq!(
        sent(&mut ui),
        vec![("folding_changed".into(), f, None, 1, "pointer")]
    );
    assert_eq!(find_control(ui.registry(), [10.0, 150.0]), Some(behind));
    assert_eq!(find_control(ui.registry(), [10.0, 5.0]), Some(f));
}

#[test]
fn ui_accept_toggles_the_focused_container() {
    let mut ui = UiTestApp::new();
    let f = foldable(&mut ui, "Section");
    ui.step();
    grab_focus(ui.registry(), f).unwrap();
    ui.events();
    ui.action("ui_accept");
    assert!(ui.get::<UiFoldable>(f).folded);
    assert_eq!(
        sent(&mut ui),
        vec![("folding_changed".into(), f, None, 1, "key")]
    );
    ui.action("ui_accept");
    assert!(!ui.get::<UiFoldable>(f).folded);
}

#[test]
fn the_title_takes_the_hover_colour_while_the_pointer_is_over_the_title_bar() {
    let mut ui = UiTestApp::new();
    let f = foldable(&mut ui, "Section");
    set_size(ui.registry(), f, [200.0, 200.0], false).unwrap();
    ui.step();
    let label = title_label(ui.registry(), f).unwrap();
    let colour = |ui: &mut UiTestApp| {
        style::value(ui.registry(), label, style::DATA_COLOR, "font_color").color()
    };
    assert_eq!(colour(&mut ui), [0.875, 0.875, 0.875, 1.0]);
    ui.mouse_motion([10.0, 5.0]);
    assert!(ui.get::<UiFoldable>(f).hovered);
    assert_eq!(colour(&mut ui), [0.95, 0.95, 0.95, 1.0]);
    ui.mouse_motion([10.0, 150.0]);
    assert!(!ui.get::<UiFoldable>(f).hovered);
    ui.mouse_motion([10.0, 5.0]);
    ui.mouse_motion([500.0, 500.0]);
    assert!(
        !ui.get::<UiFoldable>(f).hovered,
        "leaving the container clears it"
    );
    fold_foldable(ui.registry(), f).unwrap();
    ui.step();
    assert_eq!(colour(&mut ui), [1.0; 4], "folded: the collapsed colour");
}

#[test]
fn writing_folded_directly_hides_the_content_too() {
    let mut ui = UiTestApp::new();
    let f = foldable(&mut ui, "Section");
    let child = ui.spawn("control", f);
    ui.step();
    ui.get_mut::<UiFoldable>(f).folded = true;
    ui.step();
    assert!(!ui.get::<UiCanvas>(child).visible);
    let s = ui.get::<UiFoldable>(f);
    let title = Foldable::of(ui.registry(), f, &s).title;
    assert_eq!(ui.get::<UiMeasure>(f).min, title);
}

/// The renderer on the null backend and the UI module, 200² logical pixels.
fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 200,
            height: 200,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [200.0; 2], 1.0);
    app
}

/// The rects of the drawn style boxes, back to front.
fn boxes(app: &mut App) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let boxes = prims.filter(|p| p.kind_flags & 0xff == PrimKind::StyleBox as u32);
    boxes.map(|p| p.rect).collect()
}

#[test]
fn the_title_box_and_the_panel_are_drawn_and_folding_drops_the_panel() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let f = spawn(&mut app.registry, "foldable", Some(root)).unwrap();
    set_size(&mut app.registry, f, [100.0, 80.0], false).unwrap();
    app.update();
    let s = *app.registry.get::<UiFoldable>(f).unwrap();
    let h = Foldable::of(&app.registry, f, &s).title[1];
    assert_eq!(
        boxes(&mut app),
        vec![[0.0, 0.0, 100.0, h], [0.0, h, 100.0, 80.0 - h]]
    );
    fold_foldable(&mut app.registry, f).unwrap();
    app.update();
    assert_eq!(boxes(&mut app), vec![[0.0, 0.0, 100.0, h]]);
}

#[test]
fn the_api_table_folds_groups_and_fills_the_title_bar() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    use luna_ui::widgets::foldable::*;
    let mut ui = UiTestApp::new();
    let api = ui.app.api(foldable_api::NAME).unwrap();
    let root = ui.root;
    let w = &mut ui.app.registry;
    let group = w.spawn((UiFoldableGroup::default(),));
    let a = spawn(w, "foldable", Some(root)).unwrap();
    let b = spawn(w, "foldable", Some(root)).unwrap();
    for node in [a, b] {
        let join = FoldableJoin {
            node: Some(node),
            group: Some(group),
        };
        foldable_api::set_group(&api, &mut *w, &join).unwrap();
    }
    assert!(
        w.get::<UiFoldable>(b).unwrap().folded,
        "b joined a group with a expanded"
    );

    let fold = |node, folded, report| FoldableFold {
        node: Some(node),
        folded,
        report,
    };
    foldable_api::set_folded(&api, &mut *w, &fold(b, 0, 1)).unwrap();
    assert!(w.get::<UiFoldable>(a).unwrap().folded);
    let allow = FoldableAllow {
        group: Some(group),
        allow: 1,
    };
    foldable_api::set_allow_folding_all(&api, &mut *w, &allow).unwrap();
    foldable_api::set_folded(&api, &mut *w, &fold(b, 1, 0)).unwrap();
    assert_eq!(foldable_group_expanded(w, group), None);

    let control = spawn(w, "control", None).unwrap();
    let title = |control, add| FoldableTitleControl {
        node: Some(a),
        control: Some(control),
        add,
    };
    foldable_api::title_bar_control(&api, &mut *w, &title(control, 1)).unwrap();
    assert_eq!(title_bar_controls(w, a), vec![control]);
    foldable_api::title_bar_control(&api, &mut *w, &title(control, 0)).unwrap();
    assert_eq!(w.parent(control), None);
    let again = foldable_api::title_bar_control(&api, &mut *w, &title(control, 0));
    assert_eq!(again.err(), Some(INVALID));

    let missing = foldable_api::set_folded(&api, &mut *w, &fold(group, 1, 1));
    assert_eq!(missing.err(), Some(NOT_FOUND));
    let events = ui.take(&["folding_changed"]);
    assert_eq!(events, vec![("folding_changed".to_string(), b)]);
}
