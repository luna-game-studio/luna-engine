//! Static visuals: Godot's `test_nine_patch_rect.cpp`, `test_reference_rect.cpp` and
//! `test_texture_rect.cpp`, plus what panels, colour rects, separators and texture rects draw
//! (on the null backend).

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim, prim_flags,
    unpack_color,
};
use luna_ui::style::{self, AXIS_STRETCH};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::visuals::*;
use luna_ui::*;
use luna_ui::{assert_events, draw};

#[test]
fn a_nine_patch_rect_starts_empty_stretched_and_ignoring_the_mouse() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let n = ui.spawn("nine_patch_rect", root);
    ui.step();
    let p = ui.get::<UiNinePatch>(n);
    assert_eq!(p.texture, None);
    assert_eq!(p.patch_margins, [0; 4]);
    assert_eq!(p.region, [0.0; 4]);
    assert!(p.draw_center);
    assert_eq!(p.axis_stretch, [AXIS_STRETCH; 2]);
    assert_eq!(ui.get::<UiMouse>(n).filter, MOUSE_IGNORE);
    assert_eq!(ui.get::<UiMeasure>(n).min, [0.0, 0.0]);
}

#[test]
fn patch_margins_drive_the_minimum_size() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let n = ui.spawn("nine_patch_rect", root);
    ui.get_mut::<UiNinePatch>(n).patch_margins = [10, 20, 30, 40];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(n).min, [40.0, 60.0]);
    ui.get_mut::<UiNinePatch>(n).patch_margins[2] = 0;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(n).min, [10.0, 60.0]);
}

#[test]
fn a_new_texture_emits_texture_changed_and_the_same_one_does_not() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let n = ui.spawn("nine_patch_rect", root);
    let a = draw::spawn_texture(ui.registry(), 1, 1, vec![255; 4]);
    let b = draw::spawn_texture(ui.registry(), 1, 1, vec![255; 4]);
    set_nine_patch_texture(ui.registry(), n, Some(a)).unwrap();
    assert_events!(ui, "texture_changed", [n]);
    assert_eq!(ui.get::<UiNinePatch>(n).texture, Some(a));
    set_nine_patch_texture(ui.registry(), n, Some(a)).unwrap();
    assert_events!(ui, "texture_changed", []);
    set_nine_patch_texture(ui.registry(), n, Some(b)).unwrap();
    assert_events!(ui, "texture_changed", [n]);
    set_nine_patch_texture(ui.registry(), n, None).unwrap();
    assert_events!(ui, "texture_changed", [n]);
    assert_eq!(ui.get::<UiNinePatch>(n).texture, None);
}

#[test]
fn a_reference_rect_is_a_red_one_pixel_editor_only_outline_with_no_minimum() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let r = ui.spawn("reference_rect", root);
    ui.step();
    let rr = ui.get::<UiReferenceRect>(r);
    assert_eq!(rr.border_color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(rr.border_width, 1.0);
    assert!(rr.editor_only);
    assert_eq!(ui.get::<UiMouse>(r).filter, MOUSE_STOP);
    assert_eq!(ui.get::<UiMeasure>(r).min, [0.0, 0.0]);
    *ui.get_mut::<UiReferenceRect>(r) = UiReferenceRect {
        border_color: [0.0, 1.0, 0.0, 1.0],
        border_width: 4.0,
        editor_only: false,
    };
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(r).min, [0.0, 0.0]);
}

#[test]
fn a_texture_rect_starts_keeping_the_texture_size_scaled_and_passing_the_mouse() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let t = ui.spawn("texture_rect", root);
    ui.step();
    let r = ui.get::<UiTextureRect>(t);
    assert_eq!(r.texture, None);
    assert_eq!(r.expand_mode, EXPAND_KEEP_SIZE);
    assert_eq!(r.stretch_mode, STRETCH_SCALE);
    assert!(!r.flip_h && !r.flip_v);
    assert_eq!(ui.get::<UiMouse>(t).filter, MOUSE_PASS);
    assert_eq!(ui.get::<UiMeasure>(t).min, [0.0, 0.0]);
}

fn texture_rect_64x32(ui: &mut UiTestApp, expand: u8) -> luna_ecs::Entity {
    let root = ui.root;
    let t = ui.spawn("texture_rect", root);
    let tex = draw::spawn_texture(ui.registry(), 64, 32, vec![0; 64 * 32 * 4]);
    *ui.get_mut::<UiTextureRect>(t) = UiTextureRect {
        texture: Some(tex),
        expand_mode: expand,
        ..UiTextureRect::default()
    };
    t
}

#[test]
fn keeping_the_size_makes_the_texture_size_the_minimum_and_ignoring_it_makes_none() {
    let mut ui = UiTestApp::new();
    let keep = texture_rect_64x32(&mut ui, EXPAND_KEEP_SIZE);
    let ignore = texture_rect_64x32(&mut ui, EXPAND_IGNORE_SIZE);
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(keep).min, [64.0, 32.0]);
    assert_eq!(ui.get::<UiMeasure>(ignore).min, [0.0, 0.0]);
    ui.get_mut::<UiTextureRect>(keep).texture = None;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(keep).min, [0.0, 0.0]);
}

#[test]
fn a_resized_texture_changes_the_minimum() {
    let mut ui = UiTestApp::new();
    let t = texture_rect_64x32(&mut ui, EXPAND_KEEP_SIZE);
    ui.step();
    let tex = ui.get::<UiTextureRect>(t).texture.unwrap();
    ui.get_mut::<draw::UiTexture>(tex).width = 16;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(t).min, [16.0, 32.0]);
}

#[test]
fn fitting_modes_make_one_side_follow_the_other_in_the_same_frame() {
    let mut ui = UiTestApp::new();
    let cases = [
        (EXPAND_FIT_WIDTH, [100.0, 0.0]),
        (EXPAND_FIT_WIDTH_PROPORTIONAL, [200.0, 0.0]),
        (EXPAND_FIT_HEIGHT, [0.0, 80.0]),
        (EXPAND_FIT_HEIGHT_PROPORTIONAL, [0.0, 40.0]),
    ];
    let nodes: Vec<_> = cases
        .iter()
        .map(|&(mode, _)| {
            let t = texture_rect_64x32(&mut ui, mode);
            set_size(ui.registry(), t, [80.0, 100.0], false).unwrap();
            t
        })
        .collect();
    ui.step();
    for (t, (mode, min)) in nodes.into_iter().zip(cases) {
        assert_eq!(ui.get::<UiMeasure>(t).min, min, "expand mode {mode}");
    }
}

/// The renderer on the null backend and the UI module, 64² logical pixels.
fn drawing_app() -> App {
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

/// A node of `kind`, `size` large, on the screen root of a fresh drawing app.
fn drawn(kind: &str, size: [f32; 2], setup: impl FnOnce(&mut Registry, Entity)) -> (App, Entity) {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, kind, Some(root)).unwrap();
    set_size(&mut app.registry, e, size, false).unwrap();
    setup(&mut app.registry, e);
    app.update();
    (app, e)
}

/// The drawn primitives, back to front.
fn prims(app: &mut App) -> Vec<UiPrim> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    ui.order.iter().map(|&i| ui.prims[i as usize]).collect()
}

fn kind(p: &UiPrim) -> u32 {
    p.kind_flags & 0xff
}

fn texture_64x32(registry: &mut Registry) -> Entity {
    draw::spawn_texture(registry, 64, 32, vec![255; 64 * 32 * 4])
}

#[test]
fn a_panel_draws_its_panel_style_box_over_the_node() {
    let (mut app, _) = drawn("panel", [40.0, 30.0], |_, _| {});
    let p = prims(&mut app);
    assert_eq!(p.len(), 1);
    assert_eq!(kind(&p[0]), PrimKind::StyleBox as u32);
    assert_eq!(p[0].rect, [0.0, 0.0, 40.0, 30.0]);
}

#[test]
fn a_colour_rect_fills_the_node_white_by_default() {
    let (mut app, e) = drawn("color_rect", [40.0, 30.0], |_, _| {});
    assert_eq!(app.registry.get::<UiColorRect>(e).unwrap().color, [1.0; 4]);
    assert_eq!(app.registry.get::<UiMouse>(e).unwrap().filter, MOUSE_STOP);
    let p = prims(&mut app);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].rect, [0.0, 0.0, 40.0, 30.0]);
    assert_eq!(unpack_color(p[0].c0), [1.0; 4]);
}

#[test]
fn a_reference_rect_outlines_the_node_only_when_not_editor_only() {
    let (mut app, _) = drawn("reference_rect", [40.0, 30.0], |_, _| {});
    assert!(prims(&mut app).is_empty());
    let (mut app, _) = drawn("reference_rect", [40.0, 30.0], |w, e| {
        w.get_mut::<UiReferenceRect>(e).unwrap().editor_only = false;
    });
    let p = prims(&mut app);
    assert_eq!(p.len(), 1);
    // A 1-wide border straddling the node's edge.
    assert_eq!(p[0].rect, [-0.5, -0.5, 41.0, 31.0]);
    assert_eq!(p[0].p1, [1.0; 4]);
    assert_eq!(unpack_color(p[0].c1), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn a_negative_reference_rect_border_draws_as_none() {
    let (mut app, _) = drawn("reference_rect", [40.0, 30.0], |w, e| {
        let r = w.get_mut::<UiReferenceRect>(e).unwrap();
        (r.editor_only, r.border_width) = (false, -2.0);
    });
    let p = prims(&mut app);
    assert!(p.iter().all(|p| p.p1 == [0.0; 4]), "{p:?}");
}

#[test]
fn separators_draw_their_line_centred_across_the_node_and_have_godot_s_minimum() {
    let (mut app, h) = drawn("hseparator", [100.0, 11.0], |_, _| {});
    assert_eq!(app.registry.get::<UiMeasure>(h).unwrap().min, [3.0, 4.0]);
    let p = prims(&mut app);
    assert_eq!(p.len(), 1);
    // A zero-high strip at (11 - 0) / 2 = 5; the line grows 1 past each end.
    assert_eq!(p[0].rect, [-1.0, 5.0, 102.0, 1.0]);
    assert_eq!(unpack_color(p[0].c0), [0.5, 0.5, 0.5, 1.0]);
    let (mut app, v) = drawn("vseparator", [11.0, 100.0], |_, _| {});
    assert_eq!(app.registry.get::<UiMeasure>(v).unwrap().min, [4.0, 3.0]);
    assert_eq!(prims(&mut app)[0].rect, [5.0, -1.0, 1.0, 102.0]);
}

#[test]
fn a_nine_patch_rect_draws_its_texture_with_its_margins_modes_and_centre() {
    let (mut app, _) = drawn("nine_patch_rect", [40.0, 30.0], |w, e| {
        let t = texture_64x32(w);
        *w.get_mut::<UiNinePatch>(e).unwrap() = UiNinePatch {
            texture: Some(t),
            patch_margins: [1, 2, 3, 4],
            axis_stretch: [style::AXIS_TILE, style::AXIS_TILE_FIT],
            draw_center: false,
            ..UiNinePatch::default()
        };
    });
    let p = prims(&mut app);
    assert_eq!(p.len(), 1);
    assert_eq!(kind(&p[0]), PrimKind::NinePatch as u32);
    assert_eq!(p[0].rect, [0.0, 0.0, 40.0, 30.0]);
    // A zero region is the whole texture.
    assert_eq!(p[0].p0, [0.0, 0.0, 64.0, 32.0]);
    assert_eq!(unpack_color(p[0].c1), [1.0, 2.0, 3.0, 4.0]);
    let modes = (p[0].kind_flags >> prim_flags::NINE_H_SHIFT) & 0xf;
    assert_eq!(modes, 1 | 2 << 2);
    assert_eq!(p[0].kind_flags & prim_flags::DRAW_CENTER, 0);
}

/// The one primitive a 50 × 40 texture rect showing a 64 × 32 texture draws in `stretch` mode.
fn texture_rect_prim(stretch: u8, flip: [bool; 2]) -> UiPrim {
    let (mut app, _) = drawn("texture_rect", [50.0, 40.0], |w, e| {
        let t = texture_64x32(w);
        *w.get_mut::<UiTextureRect>(e).unwrap() = UiTextureRect {
            texture: Some(t),
            expand_mode: EXPAND_IGNORE_SIZE,
            stretch_mode: stretch,
            flip_h: flip[0],
            flip_v: flip[1],
        };
    });
    let p = prims(&mut app);
    assert_eq!(p.len(), 1, "stretch mode {stretch}");
    assert_eq!(kind(&p[0]), PrimKind::Image as u32);
    p[0]
}

#[test]
fn stretch_modes_place_the_texture_as_godot_does() {
    let rect = |s| texture_rect_prim(s, [false; 2]).rect;
    assert_eq!(rect(STRETCH_SCALE), [0.0, 0.0, 50.0, 40.0]);
    assert_eq!(rect(STRETCH_KEEP), [0.0, 0.0, 64.0, 32.0]);
    assert_eq!(rect(STRETCH_KEEP_CENTERED), [-7.0, 4.0, 64.0, 32.0]);
    // int(64 · 40 / 32) = 80 > 50: width 50, height 32 · 50 / 64 = 25.
    assert_eq!(rect(STRETCH_KEEP_ASPECT), [0.0, 0.0, 50.0, 25.0]);
    assert_eq!(rect(STRETCH_KEEP_ASPECT_CENTERED), [0.0, 7.5, 50.0, 25.0]);
    let tile = texture_rect_prim(STRETCH_TILE, [false; 2]);
    assert_eq!(tile.rect, [0.0, 0.0, 50.0, 40.0]);
    assert_ne!(tile.kind_flags & prim_flags::TILE, 0);
    // Scale max(50 / 64, 40 / 32) = 1.25: the middle 40 × 32 texels.
    let covered = texture_rect_prim(STRETCH_KEEP_ASPECT_COVERED, [false; 2]);
    assert_eq!(covered.rect, [0.0, 0.0, 50.0, 40.0]);
    assert_eq!(covered.p0, [12.0, 0.0, 40.0, 32.0]);
}

#[test]
fn flips_mirror_the_texture_in_place() {
    let flags = |flip| texture_rect_prim(STRETCH_SCALE, flip).kind_flags;
    let (h, v) = (prim_flags::FLIP_H, prim_flags::FLIP_V);
    assert_eq!(flags([false, false]) & (h | v), 0);
    assert_eq!(flags([true, false]) & (h | v), h);
    assert_eq!(flags([false, true]) & (h | v), v);
    let p = texture_rect_prim(STRETCH_KEEP_ASPECT_COVERED, [true, true]);
    assert_eq!(p.kind_flags & (h | v), h | v);
    assert_eq!(p.rect, [0.0, 0.0, 50.0, 40.0]);
}

#[test]
fn a_texture_rect_without_a_texture_draws_nothing() {
    let (mut app, _) = drawn("texture_rect", [50.0, 40.0], |_, _| {});
    assert!(prims(&mut app).is_empty());
    let (mut app, _) = drawn("nine_patch_rect", [50.0, 40.0], |_, _| {});
    assert!(prims(&mut app).is_empty());
}

#[test]
fn changing_a_visual_repaints_it() {
    let (mut app, e) = drawn("color_rect", [40.0, 30.0], |_, _| {});
    app.registry.get_mut::<UiColorRect>(e).unwrap().color = [0.0, 0.0, 1.0, 1.0];
    app.update();
    assert_eq!(unpack_color(prims(&mut app)[0].c0), [0.0, 0.0, 1.0, 1.0]);
    set_size(&mut app.registry, e, [20.0, 10.0], false).unwrap();
    app.update();
    assert_eq!(prims(&mut app)[0].rect, [0.0, 0.0, 20.0, 10.0]);
}
