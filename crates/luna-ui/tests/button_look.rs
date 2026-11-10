//! What buttons look like: content minimums of buttons, check boxes, check buttons and link
//! buttons with the default theme, and what they draw on the null backend.

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim, unpack_color,
};
use luna_ui::style::{self, DATA_COLOR, DATA_ICON, DATA_STYLEBOX, UiStyleBoxFlat};
use luna_ui::testing::UiTestApp;
use luna_ui::text::{self, UiLabel};
use luna_ui::widgets::button::*;
use luna_ui::*;

/// A node of `kind` with `text`, stepped once; its content minimum.
fn min_of(kind: &str, text: &str, edit: impl FnOnce(&mut Registry, Entity)) -> [f32; 2] {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let e = ui.spawn(kind, root);
    text::set_text(ui.registry(), e, text);
    edit(ui.registry(), e);
    ui.step();
    ui.get::<UiMeasure>(e).min
}

fn texture(registry: &mut Registry, w: u32, h: u32) -> Entity {
    draw::spawn_texture(registry, w, h, vec![255; (w * h * 4) as usize])
}

fn icon_size(registry: &mut Registry, e: Entity, name: &str) -> [f32; 2] {
    let t = style::value(registry, e, DATA_ICON, name).entity().unwrap();
    let t = registry.get::<draw::UiTexture>(t).unwrap();
    [t.width as f32, t.height as f32]
}

/// A label's minimum for `text` with the default theme: the text's size.
fn text_size(text: &str) -> [f32; 2] {
    min_of("label", text, |_, _| {})
}

#[test]
fn an_empty_button_is_its_style_box_margins() {
    assert_eq!(min_of("button", "", |_, _| {}), [8.0, 8.0]);
}

#[test]
fn a_button_holds_its_text_inside_its_style_box() {
    let t = text_size("Hello");
    assert_eq!(
        min_of("button", "Hello", |_, _| {}),
        [t[0] + 8.0, t[1] + 8.0]
    );
}

#[test]
fn clipped_trimmed_or_wrapped_text_takes_no_width() {
    let t = text_size("Hello");
    let clip = min_of("button", "Hello", |w, e| {
        w.get_mut::<UiLabel>(e).unwrap().clip_text = true
    });
    assert_eq!(clip, [8.0, t[1] + 8.0]);
}

#[test]
fn an_icon_beside_the_text_adds_its_width_and_the_separation() {
    let t = text_size("Hello");
    let mut icon = None;
    let m = min_of("button", "Hello", |w, e| {
        let tex = texture(w, 16, 40);
        icon = Some(tex);
        w.get_mut::<UiButton>(e).unwrap().icon = Some(tex);
    });
    assert_eq!(m, [t[0] + 4.0 + 16.0 + 8.0, 40.0 + 8.0]);
    let alone = min_of("button", "", |w, e| {
        w.get_mut::<UiButton>(e).unwrap().icon = Some(texture(w, 16, 40));
    });
    assert_eq!(alone, [16.0 + 8.0, 40.0 + 8.0], "no text, no separation");
}

#[test]
fn an_icon_above_the_text_adds_its_height() {
    let t = text_size("Hello");
    let m = min_of("button", "Hello", |w, e| {
        let b = w.get_mut::<UiButton>(e).unwrap();
        b.v_icon_align = text::VALIGN_TOP;
        b.icon_align = text::ALIGN_H_CENTER;
        let tex = texture(w, 16, 10);
        w.get_mut::<UiButton>(e).unwrap().icon = Some(tex);
    });
    // Godot adds the font height to the text's and the icon's (one line: the same height).
    assert_eq!(m, [t[0].max(16.0) + 8.0, t[1] + 10.0 + t[1] + 8.0]);
}

#[test]
fn a_check_box_adds_its_indicator_before_the_text() {
    let t = text_size("Hello");
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let c = ui.spawn("check_box", root);
    text::set_text(ui.registry(), c, "Hello");
    ui.step();
    assert!(ui.get::<UiPressable>(c).toggle_mode);
    assert_eq!(ui.get::<UiLabel>(c).h_align, text::ALIGN_LEFT);
    let ind = icon_size(ui.registry(), c, "checked");
    assert_eq!(
        ui.get::<UiMeasure>(c).min,
        [t[0] + 4.0 + ind[0] + 8.0, t[1].max(ind[1]) + 8.0]
    );
}

#[test]
fn a_check_button_adds_its_switch() {
    let t = text_size("Hello");
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let c = ui.spawn("check_button", root);
    text::set_text(ui.registry(), c, "Hello");
    ui.step();
    let ind = icon_size(ui.registry(), c, "checked");
    // Check buttons pad 6 left and right, 4 above and below.
    assert_eq!(
        ui.get::<UiMeasure>(c).min,
        [t[0] + 4.0 + ind[0] + 12.0, t[1].max(ind[1]) + 8.0]
    );
}

#[test]
fn a_link_button_is_its_text_and_points() {
    let t = text_size("Docs");
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let l = ui.spawn("link_button", root);
    text::set_text(ui.registry(), l, "Docs");
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(l).min, t);
    assert_eq!(ui.get::<UiFocus>(l).mode, FOCUS_ACCESSIBILITY);
    assert_eq!(ui.get::<UiMouse>(l).cursor, CURSOR_POINTING_HAND);
    assert_eq!(ui.get::<UiLink>(l).underline, UNDERLINE_ALWAYS);
}

#[test]
fn pressing_a_link_button_opens_its_uri() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let l = ui.spawn("link_button", root);
    set_link_uri(ui.registry(), l, "https://example.com/");
    press(ui.registry(), l).unwrap();
    let services = luna_platform_module::services(ui.registry()).unwrap();
    assert_eq!(services.opened_uris(), ["https://example.com/"]);
}

fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 200,
            height: 100,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [200.0, 100.0], 1.0);
    app
}

/// A 100 × 40 node of `kind` at (0, 0) with `text`, drawn once.
fn drawn(kind: &str, text: &str, edit: impl FnOnce(&mut Registry, Entity)) -> (App, Entity) {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, kind, Some(root)).unwrap();
    set_size(&mut app.registry, e, [100.0, 40.0], false).unwrap();
    text::set_text(&mut app.registry, e, text);
    edit(&mut app.registry, e);
    app.update();
    (app, e)
}

fn prims(app: &mut App) -> Vec<UiPrim> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    ui.order.iter().map(|&i| ui.prims[i as usize]).collect()
}

fn kind(p: &UiPrim) -> u32 {
    p.kind_flags & 0xff
}

fn box_color(registry: &mut Registry, e: Entity, name: &str) -> [f32; 4] {
    let b = style::value(registry, e, DATA_STYLEBOX, name)
        .entity()
        .unwrap();
    registry.get::<UiStyleBoxFlat>(b).unwrap().bg_color
}

fn theme_color(registry: &mut Registry, e: Entity, name: &str) -> [f32; 4] {
    style::value(registry, e, DATA_COLOR, name).color()
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
}

#[test]
fn a_button_draws_the_box_of_its_state_then_its_text_in_the_state_colour() {
    let (mut app, b) = drawn("button", "Go", |_, _| {});
    let ps = prims(&mut app);
    assert_eq!(kind(&ps[0]), PrimKind::StyleBox as u32);
    assert_eq!(ps[0].rect[2..], [100.0, 40.0]);
    let normal = box_color(&mut app.registry, b, "normal");
    assert!(near(unpack_color(ps[0].c0), normal));
    let glyphs: Vec<_> = ps
        .iter()
        .filter(|p| kind(p) == PrimKind::GlyphGray as u32)
        .collect();
    assert_eq!(glyphs.len(), 2);
    let font = theme_color(&mut app.registry, b, "font_color");
    assert!(near(unpack_color(glyphs[0].c0), font));
    // Centred text.
    let left = glyphs[0].rect[0];
    let right = glyphs[1].rect[0] + glyphs[1].rect[2];
    assert!((left - (100.0 - right)).abs() < 3.0, "{left} {right}");

    set_disabled(&mut app.registry, b, true);
    app.update();
    let ps = prims(&mut app);
    let disabled = box_color(&mut app.registry, b, "disabled");
    assert!(near(unpack_color(ps[0].c0), disabled));
    let font = theme_color(&mut app.registry, b, "font_disabled_color");
    let glyph = ps.iter().find(|p| kind(p) == PrimKind::GlyphGray as u32);
    assert!(near(unpack_color(glyph.unwrap().c0), font));
}

#[test]
fn a_flat_button_draws_no_box() {
    let (mut app, _) = drawn("button", "", |w, e| {
        w.get_mut::<UiButton>(e).unwrap().flat = true;
    });
    assert!(prims(&mut app).is_empty());
}

#[test]
fn a_focused_button_draws_the_focus_box_over_its_box() {
    let (mut app, b) = drawn("button", "", |w, e| grab_focus(w, e).unwrap());
    let ps = prims(&mut app);
    assert_eq!(ps.len(), 2);
    let _ = b;
    assert_eq!(kind(&ps[1]), PrimKind::StyleBox as u32);
}

#[test]
fn an_icon_draws_at_the_left_margin_centred_vertically() {
    let (mut app, _) = drawn("button", "", |w, e| {
        let t = texture(w, 16, 10);
        w.get_mut::<UiButton>(e).unwrap().icon = Some(t);
    });
    let ps = prims(&mut app);
    let icon = ps
        .iter()
        .find(|p| kind(p) == PrimKind::Image as u32)
        .unwrap();
    // No text: the content box is the node less the 4-pixel margins.
    assert_eq!(icon.rect, [4.0, 15.0, 16.0, 10.0]);
}

#[test]
fn a_check_box_draws_its_indicator_at_the_left_margin() {
    let (mut app, c) = drawn("check_box", "", |_, _| {});
    let ind = icon_size(&mut app.registry, c, "unchecked");
    let ps = prims(&mut app);
    let icon = ps
        .iter()
        .find(|p| kind(p) == PrimKind::Image as u32)
        .unwrap();
    let y = ((40.0 - ind[1]) / 2.0).trunc();
    assert_eq!(icon.rect, [4.0, y, ind[0], ind[1]]);
}

#[test]
fn a_link_button_underlines_its_text() {
    let (mut app, _) = drawn("link_button", "Docs", |_, _| {});
    let ps = prims(&mut app);
    assert!(ps.iter().any(|p| kind(p) == PrimKind::Line as u32));
    let (mut app, _) = drawn("link_button", "Docs", |w, e| {
        w.get_mut::<UiLink>(e).unwrap().underline = UNDERLINE_NEVER;
    });
    let ps = prims(&mut app);
    assert!(!ps.iter().any(|p| kind(p) == PrimKind::Line as u32));
}
