//! Live themes: what a node reads follows its themes from the next frame on, and only the
//! nodes a change restyles are told and painted again.

use luna_app::App;
use luna_renderer::{Backend, RendererConfig, RendererModule, Target};
use luna_ui::assert_events;
use luna_ui::style::*;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

#[test]
fn a_box_s_separation_follows_its_themes() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let hbox = ui.spawn("hbox", root);
    let a = ui.spawn("control", hbox);
    let b = ui.spawn("control", hbox);
    ui.place(a).min_size = [10.0, 10.0];
    ui.place(b).min_size = [10.0, 10.0];
    ui.step();
    assert_eq!(ui.position(b)[0], 14.0, "the default theme's 4");
    assert_events!(ui, "theme_changed", []);

    let t = spawn_theme(ui.registry());
    let sep = |v| ThemeValue::Constant(v);
    set_item(ui.registry(), t, "separation", "HBoxContainer", sep(10)).unwrap();
    ui.get_mut::<UiStyle>(root).theme = Some(t);
    ui.step();
    assert_eq!(ui.position(b)[0], 20.0);
    assert_events!(ui, "theme_changed", [hbox]);

    // An item no node reads restyles nothing.
    set_item(ui.registry(), t, "separation", "VBoxContainer", sep(30)).unwrap();
    ui.step();
    assert_events!(ui, "theme_changed", []);

    set_item(ui.registry(), t, "separation", "HBoxContainer", sep(2)).unwrap();
    ui.step();
    assert_eq!(ui.position(b)[0], 12.0);
    assert_events!(ui, "theme_changed", [hbox]);

    // The box's own value wins.
    ui.get_mut::<UiBox>(hbox).separation = 0;
    ui.step();
    assert_eq!(ui.position(b)[0], 10.0);
}

#[test]
fn a_label_s_font_size_and_colour_come_from_its_themes() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let label = ui.spawn("label", root);
    text::set_text(ui.registry(), label, "Hi");
    ui.step();
    let small = ui.size(label)[1];
    let white = resolve(ui.registry(), label, DATA_COLOR, "font_color", "");
    assert_eq!(white.color(), [1.0; 4], "Godot's Label is white");

    set_override(ui.registry(), label, "font_size", ThemeValue::FontSize(32)).unwrap();
    ui.step();
    assert!(
        ui.size(label)[1] > 1.8 * small,
        "{small} → {}",
        ui.size(label)[1]
    );
    assert_events!(ui, "theme_changed", [label]);

    // A placeholder removes the node's own value.
    set_override(ui.registry(), label, "font_size", ThemeValue::FontSize(-1)).unwrap();
    ui.step();
    assert_eq!(ui.size(label)[1], small);
}

#[test]
fn moving_a_node_under_another_theme_restyles_it() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let themed = ui.spawn("control", root);
    let t = spawn_theme(ui.registry());
    set_item(
        ui.registry(),
        t,
        "separation",
        "BoxContainer",
        ThemeValue::Constant(9),
    )
    .unwrap();
    ui.get_mut::<UiStyle>(themed).theme = Some(t);
    let vbox = ui.spawn("vbox", root);
    ui.step();
    ui.events();
    ui.registry().attach(vbox, themed, None).unwrap();
    ui.step();
    let sep = resolve(ui.registry(), vbox, DATA_CONSTANT, "separation", "").int();
    assert_eq!(sep, 9);
    assert_events!(ui, "theme_changed", [vbox]);
}

fn draw_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [64.0; 2], 1.0);
    app
}

fn painted(app: &App) -> u32 {
    luna_ui::draw_stats(&app.registry).unwrap().painted_nodes
}

#[test]
fn a_theme_change_repaints_only_the_nodes_it_restyles() {
    let mut app = draw_app();
    let w = &mut app.registry;
    let root = screen_root(w).unwrap();
    let holder = spawn(w, "control", Some(root)).unwrap();
    let a = spawn(w, "panel_container", Some(holder)).unwrap();
    let b = spawn(w, "panel_container", Some(root)).unwrap();
    for e in [a, b] {
        set_size(w, e, [20.0, 20.0], false).unwrap();
    }
    app.update();
    assert_eq!(painted(&app), 2);
    app.update();
    assert_eq!(painted(&app), 0);

    let w = &mut app.registry;
    let red = w.spawn((UiStyleBoxFlat {
        bg_color: [1.0, 0.0, 0.0, 1.0],
        ..UiStyleBoxFlat::default()
    },));
    let t = spawn_theme(w);
    set_item(
        w,
        t,
        "panel",
        "PanelContainer",
        ThemeValue::StyleBox(Some(red)),
    )
    .unwrap();
    w.get_mut::<UiStyle>(holder).unwrap().theme = Some(t);
    app.update();
    assert_eq!(painted(&app), 1, "only the panel under the theme");

    app.registry
        .get_mut::<UiStyleBoxFlat>(red)
        .unwrap()
        .bg_color = [0.0, 1.0, 0.0, 1.0];
    app.update();
    assert_eq!(painted(&app), 1, "only the panel drawing the box");
}

#[test]
fn an_icon_is_rasterised_from_its_svg_when_drawn() {
    let mut app = draw_app();
    let w = &mut app.registry;
    let root = screen_root(w).unwrap();
    let node = spawn(w, "control", Some(root)).unwrap();
    let icon = resolve(w, node, DATA_ICON, "checked", "CheckBox")
        .entity()
        .unwrap();
    let mut l = draw::DrawList::new();
    l.texture(icon, [0.0, 0.0], [1.0; 4]);
    draw::set_draw(w, node, &l);
    app.update();
    let pixels = app.registry.blob_id(luna_renderer::PIXELS_BLOB).unwrap();
    let mut textures = vec![];
    app.registry
        .query::<(luna_ecs::Entity, &luna_renderer::UiDrawTexture)>()
        .for_each(&mut app.registry, |(e, _)| textures.push(e));
    let covered: usize = (textures.iter())
        .map(|&t| {
            let rgba = app.registry.blob(t, pixels).unwrap();
            rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count()
        })
        .sum();
    // A 16 × 16 icon: a rounded 14 × 14 square and a check mark.
    assert!((150..=256).contains(&covered), "{covered} texels drawn");
}

#[test]
fn a_theme_scale_rebuilds_the_default_theme_with_godot_s_quirks() {
    let mut ui = UiTestApp::new();
    let w = ui.registry();
    let theme = default_theme(w).unwrap();
    let svg = w.blob_id(luna_ui::draw::SVG_BLOB).unwrap();
    let before = w
        .children(theme)
        .filter(|&e| w.blob(e, svg).is_some())
        .count();
    let s = settings_entity(ui.registry()).unwrap();
    ui.get_mut::<UiSettings>(s).theme_scale = 2.0;
    ui.step();
    let w = ui.registry();
    let theme = default_theme(w).unwrap();
    let t = *w.get::<UiTheme>(theme).unwrap();
    assert_eq!((t.default_font_size, t.default_base_scale), (32, 2.0));
    let get = |dt, name, ty| item(w, theme, dt, name, ty).unwrap();
    let flat = |name, ty| {
        let e = get(DATA_STYLEBOX, name, ty).entity().unwrap();
        *w.get::<UiStyleBoxFlat>(e).unwrap()
    };
    assert_eq!(get(DATA_CONSTANT, "h_separation", "Button").int(), 8);
    assert_eq!(get(DATA_CONSTANT, "title_height", "Window").int(), 72);
    // Not scaled: header sizes and the line edit's bottom border.
    assert_eq!(get(DATA_FONT_SIZE, "font_size", "HeaderSmall").int(), 20);
    assert_eq!(flat("normal", "LineEdit").border_widths[3], 2);
    let button = flat("normal", "Button");
    assert_eq!(
        (
            button.content_margins,
            button.corner_radii,
            button.corner_detail
        ),
        ([8.0; 4], [6; 4], 10)
    );
    let e = get(DATA_ICON, "checked", "CheckBox").entity().unwrap();
    let icon = *w.get::<luna_ui::draw::UiTexture>(e).unwrap();
    assert_eq!((icon.width, icon.height), (32, 32));
    // The rebuild replaced the resources of the first build.
    let svg = w.blob_id(luna_ui::draw::SVG_BLOB).unwrap();
    let icons = w
        .children(theme)
        .filter(|&e| w.blob(e, svg).is_some())
        .count();
    assert_eq!(icons, before);
}
