//! Style boxes as data: their defaults, content margins, minimum size, offset and draw rect.

use luna_ecs::{Entity, Registry};
use luna_ui::style::*;

fn registry() -> Registry {
    let mut w = Registry::new();
    luna_ui::init(&mut w);
    w
}

fn boxed<C: luna_ecs::Component>(w: &mut Registry, c: C) -> Entity {
    w.spawn((c,))
}

fn style_box(w: &Registry, e: Entity) -> StyleBox {
    StyleBox::get(w, e).expect("a style box")
}

#[test]
fn an_empty_box_starts_unset_with_no_offset() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxEmpty::default());
    let b = style_box(&w, e);
    assert_eq!(b.content_margins(), [-1.0; 4]);
    assert_eq!(b.offset(), [0.0, 0.0]);
}

#[test]
fn content_margins_read_back_as_written() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxEmpty::default());
    w.get_mut::<UiStyleBoxEmpty>(e).unwrap().content_margins = [2.0, 3.0, 4.0, 5.0];
    assert_eq!(style_box(&w, e).content_margins(), [2.0, 3.0, 4.0, 5.0]);
    w.get_mut::<UiStyleBoxEmpty>(e).unwrap().content_margins = [10.0; 4];
    assert_eq!(style_box(&w, e).content_margins(), [10.0; 4]);
}

#[test]
fn a_negative_content_margin_falls_back_to_the_box_s_own_margin() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxEmpty::default());
    w.get_mut::<UiStyleBoxEmpty>(e).unwrap().content_margins = [-1.0, 3.0, -2.0, 4.0];
    let b = style_box(&w, e);
    assert_eq!(
        [SIDE_LEFT, SIDE_TOP, SIDE_RIGHT, SIDE_BOTTOM].map(|s| b.margin(s)),
        [0.0, 3.0, 0.0, 4.0]
    );
}

#[test]
fn the_minimum_size_adds_opposite_margins_and_the_offset_is_left_and_top() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxEmpty::default());
    w.get_mut::<UiStyleBoxEmpty>(e).unwrap().content_margins = [-1.0, 2.0, 5.0, 15.0];
    assert_eq!(style_box(&w, e).min_size(), [5.0, 17.0]);
    w.get_mut::<UiStyleBoxEmpty>(e).unwrap().content_margins = [-3.0, 5.0, 1.0, 2.0];
    assert_eq!(style_box(&w, e).offset(), [0.0, 5.0]);
}

#[test]
fn a_line_box_defaults_to_one_black_horizontal_pixel_grown_one_each_end() {
    let l = UiStyleBoxLine::default();
    assert_eq!(l.color, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(l.thickness, 1);
    assert!(!l.vertical);
    assert_eq!((l.grow_begin, l.grow_end), (1.0, 1.0));
    assert_eq!(l.content_margins, [-1.0; 4]);
}

#[test]
fn a_line_box_keeps_colour_thickness_direction_and_growth() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxLine::default());
    {
        let l = &mut *w.get_mut::<UiStyleBoxLine>(e).unwrap();
        l.color = [0.1, 0.2, 0.3, 1.0];
        l.thickness = 5;
        l.vertical = true;
        l.grow_begin = 3.5;
        l.grow_end = 3.5;
    }
    let l = *w.get::<UiStyleBoxLine>(e).unwrap();
    assert_eq!(l.color, [0.1, 0.2, 0.3, 1.0]);
    assert_eq!(l.thickness, 5);
    assert!(l.vertical);
    assert_eq!((l.grow_begin, l.grow_end), (3.5, 3.5));
}

#[test]
fn a_line_box_s_own_margin_is_half_its_thickness_across_the_line() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxLine::default());
    assert_eq!(style_box(&w, e).min_size(), [0.0, 1.0]);
    w.get_mut::<UiStyleBoxLine>(e).unwrap().thickness = 5;
    assert_eq!(style_box(&w, e).offset(), [0.0, 2.5]);
    w.get_mut::<UiStyleBoxLine>(e).unwrap().vertical = true;
    assert_eq!(style_box(&w, e).min_size(), [5.0, 0.0]);
}

#[test]
fn a_texture_box_defaults_to_stretching_the_whole_untinted_texture() {
    let t = UiStyleBoxTexture::default();
    assert_eq!(t.axis_stretch, [AXIS_STRETCH; 2]);
    assert!(t.draw_center);
    assert_eq!(t.expand_margins, [0.0; 4]);
    assert_eq!(t.modulate, [1.0; 4]);
    assert_eq!(t.region, [0.0; 4]);
    assert_eq!(t.texture, None);
    assert_eq!(t.texture_margins, [0.0; 4]);
    assert_eq!(t.content_margins, [-1.0; 4]);
}

#[test]
fn a_texture_box_keeps_its_texture_margins_region_and_modes() {
    let mut w = registry();
    let tex = w.spawn((luna_ui::UiRect::default(),));
    let e = boxed(&mut w, UiStyleBoxTexture::default());
    for (margins, region, modes, center, modulate) in [
        (
            [1.0; 4],
            [1.0; 4],
            [AXIS_TILE, AXIS_TILE_FIT],
            false,
            [0.0; 4],
        ),
        (
            [2.0; 4],
            [0.0; 4],
            [AXIS_TILE_FIT, AXIS_TILE],
            true,
            [1.0; 4],
        ),
        (
            [3.0, 4.0, 5.0, 6.0],
            [0.0; 4],
            [AXIS_STRETCH; 2],
            true,
            [1.0; 4],
        ),
    ] {
        {
            let t = &mut *w.get_mut::<UiStyleBoxTexture>(e).unwrap();
            t.texture = Some(tex);
            t.texture_margins = margins;
            t.expand_margins = margins;
            t.region = region;
            t.axis_stretch = modes;
            t.draw_center = center;
            t.modulate = modulate;
        }
        let t = *w.get::<UiStyleBoxTexture>(e).unwrap();
        assert_eq!(t.texture, Some(tex));
        assert_eq!((t.texture_margins, t.expand_margins), (margins, margins));
        assert_eq!((t.region, t.axis_stretch), (region, modes));
        assert_eq!((t.draw_center, t.modulate), (center, modulate));
    }
}

#[test]
fn a_texture_box_s_own_margins_are_its_texture_margins() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxTexture::default());
    w.get_mut::<UiStyleBoxTexture>(e).unwrap().texture_margins = [3.0, 4.0, 5.0, 6.0];
    w.get_mut::<UiStyleBoxTexture>(e).unwrap().content_margins[SIDE_RIGHT] = 1.0;
    let b = style_box(&w, e);
    assert_eq!(b.min_size(), [4.0, 10.0]);
    assert_eq!(b.offset(), [3.0, 4.0]);
}

#[test]
fn a_texture_box_draws_over_its_rect_grown_by_the_expand_margins() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxTexture::default());
    w.get_mut::<UiStyleBoxTexture>(e).unwrap().expand_margins = [5.0; 4];
    assert_eq!(
        style_box(&w, e).draw_rect([0.0, 0.0, 1.0, 1.0]),
        [-5.0, -5.0, 11.0, 11.0]
    );
}

#[test]
fn a_flat_box_defaults_to_a_grey_square_with_no_border() {
    let f = UiStyleBoxFlat::default();
    assert_eq!(f.bg_color, [0.6, 0.6, 0.6, 1.0]);
    assert_eq!(f.border_color, [0.8, 0.8, 0.8, 1.0]);
    assert_eq!(f.shadow_color, [0.0, 0.0, 0.0, 0.6]);
    assert_eq!((f.border_widths, f.corner_radii), ([0; 4], [0; 4]));
    assert_eq!((f.expand_margins, f.content_margins), ([0.0; 4], [-1.0; 4]));
    assert_eq!(
        (f.skew, f.shadow_offset, f.shadow_size),
        ([0.0; 2], [0.0; 2], 0)
    );
    assert_eq!((f.corner_detail, f.aa_size), (8, 1.0));
    assert!(f.draw_center && f.anti_aliasing && !f.border_blend);
}

#[test]
fn a_flat_box_s_own_margins_are_its_border_widths() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxFlat::default());
    w.get_mut::<UiStyleBoxFlat>(e).unwrap().border_widths = [1, 2, 3, 4];
    let b = style_box(&w, e);
    assert_eq!(b.min_size(), [4.0, 6.0]);
    assert_eq!(b.offset(), [1.0, 2.0]);
}

#[test]
fn a_flat_box_draws_over_its_expanded_rect_merged_with_its_shadow() {
    let mut w = registry();
    let e = boxed(&mut w, UiStyleBoxFlat::default());
    w.get_mut::<UiStyleBoxFlat>(e).unwrap().expand_margins = [1.0, 2.0, 3.0, 4.0];
    let rect = [10.0, 10.0, 20.0, 20.0];
    assert_eq!(style_box(&w, e).draw_rect(rect), [9.0, 8.0, 24.0, 26.0]);
    {
        let f = &mut *w.get_mut::<UiStyleBoxFlat>(e).unwrap();
        f.shadow_size = 5;
        f.shadow_offset = [10.0, 0.0];
    }
    // The shadow is the expanded rect grown by 5 and moved 10 right.
    assert_eq!(style_box(&w, e).draw_rect(rect), [9.0, 3.0, 39.0, 36.0]);
}

#[test]
fn only_style_box_entities_are_style_boxes() {
    let mut w = registry();
    let e = w.spawn((luna_ui::UiRect::default(),));
    assert!(StyleBox::get(&w, e).is_none());
}

// ---- drawing (null backend) ----

use luna_app::App;
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim, prim_flags,
    unpack_color,
};
use luna_ui::draw::{DrawList, set_draw, spawn_texture};

fn app() -> App {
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
    app.add_module(luna_ui::UiModule::default()).unwrap();
    luna_ui::set_screen_size(&mut app.registry, [64.0; 2], 1.0);
    app
}

/// A node drawing style box `b` over `rect`.
fn drawer(app: &mut App, b: Entity, rect: [f32; 4]) -> Entity {
    let root = luna_ui::screen_root(&mut app.registry);
    let e = luna_ui::spawn(&mut app.registry, "control", root).unwrap();
    let mut l = DrawList::new();
    l.style_box(b, rect);
    set_draw(&mut app.registry, e, &l);
    e
}

/// The drawn primitives, back to front.
fn prims(app: &mut App) -> Vec<UiPrim> {
    let root = luna_ui::screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    ui.order.iter().map(|&i| ui.prims[i as usize]).collect()
}

fn kind(p: &UiPrim) -> u32 {
    p.kind_flags & 0xff
}

fn painted(app: &App) -> u32 {
    luna_ui::draw_stats(&app.registry).unwrap().painted_nodes
}

#[test]
fn a_shared_style_box_restyles_every_node_drawing_it() {
    let mut app = app();
    let b = app.registry.spawn((UiStyleBoxFlat::default(),));
    drawer(&mut app, b, [0.0, 0.0, 10.0, 10.0]);
    drawer(&mut app, b, [20.0, 0.0, 10.0, 10.0]);
    app.update();
    assert_eq!(prims(&mut app).len(), 2);
    app.update();
    assert_eq!(painted(&app), 0);
    app.registry.get_mut::<UiStyleBoxFlat>(b).unwrap().bg_color = [1.0, 0.0, 0.0, 1.0];
    app.update();
    assert_eq!(painted(&app), 2);
    for p in prims(&mut app) {
        assert_eq!(unpack_color(p.c0), [1.0, 0.0, 0.0, 1.0]);
    }
    app.registry.despawn(b);
    app.update();
    assert!(prims(&mut app).is_empty(), "a despawned box draws nothing");
}

#[test]
fn an_empty_box_draws_nothing() {
    let mut app = app();
    let b = app.registry.spawn((UiStyleBoxEmpty::default(),));
    drawer(&mut app, b, [0.0, 0.0, 10.0, 10.0]);
    app.update();
    assert!(prims(&mut app).is_empty());
}

#[test]
fn a_line_box_draws_a_bar_along_the_top_of_the_truncated_rect() {
    let mut app = app();
    let line = UiStyleBoxLine {
        color: [0.0, 0.0, 1.0, 1.0],
        thickness: 3,
        grow_begin: 0.5,
        grow_end: 0.25,
        ..UiStyleBoxLine::default()
    };
    let b = app.registry.spawn((line,));
    drawer(&mut app, b, [2.7, 3.9, 10.5, 4.0]);
    let v = app.registry.spawn((UiStyleBoxLine {
        vertical: true,
        ..line
    },));
    drawer(&mut app, v, [2.7, 3.9, 10.5, 4.0]);
    app.update();
    let p = prims(&mut app);
    assert_eq!(p.len(), 2);
    assert_eq!(kind(&p[0]), PrimKind::Box as u32);
    // (2, 3, 10, 4) as integers; the start - 0.5 and the length + 0.75 truncate again.
    assert_eq!(p[0].rect, [1.0, 3.0, 10.0, 3.0]);
    assert_eq!(p[1].rect, [2.0, 2.0, 3.0, 4.0]);
    assert_eq!(unpack_color(p[0].c0), [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn a_texture_box_draws_a_nine_patch_of_the_whole_texture_over_the_expanded_rect() {
    let mut app = app();
    let tex = spawn_texture(&mut app.registry, 8, 6, vec![255; 8 * 6 * 4]);
    let b = app.registry.spawn((UiStyleBoxTexture {
        texture: Some(tex),
        texture_margins: [1.0, 2.0, 3.0, 2.0],
        expand_margins: [1.0; 4],
        axis_stretch: [AXIS_TILE, AXIS_TILE_FIT],
        draw_center: false,
        ..UiStyleBoxTexture::default()
    },));
    drawer(&mut app, b, [10.0, 10.0, 20.0, 20.0]);
    app.update();
    let p = prims(&mut app);
    assert_eq!(p.len(), 1);
    assert_eq!(kind(&p[0]), PrimKind::NinePatch as u32);
    assert_eq!(p[0].rect, [9.0, 9.0, 22.0, 22.0]);
    assert_eq!(p[0].p0, [0.0, 0.0, 8.0, 6.0]);
    assert_eq!(unpack_color(p[0].c1), [1.0, 2.0, 3.0, 2.0]);
    let modes = p[0].kind_flags >> prim_flags::NINE_H_SHIFT & 0xf;
    assert_eq!(modes, 1 | 2 << 2);
    assert_eq!(p[0].kind_flags & prim_flags::DRAW_CENTER, 0);
    let none = app.registry.spawn((UiStyleBoxTexture::default(),));
    drawer(&mut app, none, [0.0; 4]);
    app.update();
    assert_eq!(prims(&mut app).len(), 1, "no texture, nothing drawn");
}

#[test]
fn a_flat_box_clamps_its_radii_to_fit_and_draws_its_shadow_first() {
    let mut app = app();
    let b = app.registry.spawn((UiStyleBoxFlat {
        corner_radii: [40; 4],
        border_widths: [2; 4],
        shadow_size: 4,
        shadow_offset: [1.0, 2.0],
        corner_detail: 50,
        ..UiStyleBoxFlat::default()
    },));
    drawer(&mut app, b, [10.0, 10.0, 30.0, 20.0]);
    app.update();
    let p = prims(&mut app);
    assert_eq!(p.len(), 2);
    assert!(p.iter().all(|p| kind(p) == PrimKind::StyleBox as u32));
    let (shadow, body) = (p[0], p[1]);
    assert_ne!(shadow.kind_flags & prim_flags::STYLE_SHADOW, 0);
    assert_eq!(shadow.rect, [11.0, 12.0, 30.0, 20.0]);
    assert_eq!(f32::from_bits(shadow.extra), 4.0);
    // 40 + 40 on a 20-high side scale to 10 each.
    assert_eq!(
        (body.rect, body.p0, body.p1),
        ([10.0, 10.0, 30.0, 20.0], [10.0; 4], [2.0; 4])
    );
    assert_eq!(
        body.kind_flags >> prim_flags::DETAIL_SHIFT,
        20,
        "detail clamped to 20"
    );
    assert_ne!(body.kind_flags & prim_flags::AA, 0);
    assert_eq!(f32::from_bits(body.extra), 1.0);
}

#[test]
fn a_flat_box_draws_nothing_without_border_centre_or_shadow_or_area() {
    let mut app = app();
    let none = app.registry.spawn((UiStyleBoxFlat {
        draw_center: false,
        ..UiStyleBoxFlat::default()
    },));
    drawer(&mut app, none, [0.0, 0.0, 10.0, 10.0]);
    let flat = app.registry.spawn((UiStyleBoxFlat::default(),));
    drawer(&mut app, flat, [0.0, 0.0, 10.0, 0.0]);
    app.update();
    assert!(prims(&mut app).is_empty());
}

#[test]
fn a_skewed_panel_box_is_sheared_by_its_own_transform_entry() {
    let mut app = app();
    let root = luna_ui::screen_root(&mut app.registry);
    let mut panel = |skew: [f32; 2], offsets: [f32; 4]| {
        let e = luna_ui::spawn(&mut app.registry, "panel", root).unwrap();
        app.registry.get_mut::<luna_ui::UiPlace>(e).unwrap().offsets = offsets;
        let b = app.registry.spawn((UiStyleBoxFlat {
            skew,
            ..UiStyleBoxFlat::default()
        },));
        set_overrides(
            &mut app.registry,
            e,
            [("panel", ThemeValue::StyleBox(Some(b)))],
        )
        .unwrap();
    };
    // The neighbour's entry follows the skewed panel's; the shear must not land on it.
    panel([0.5, 0.0], [0.0, 0.0, 10.0, 20.0]);
    panel([0.0, 0.0], [30.0, 0.0, 40.0, 10.0]);
    app.update();
    let p = prims(&mut app);
    let ui = UiDrawData::read(&app.registry, root.unwrap());
    let skewed = ui.xforms[p[0].xform as usize];
    assert_eq!(skewed.axes, [1.0, 0.0, -0.5, 1.0]);
    assert_eq!(skewed.origin, [5.0, 0.0]);
    let plain = ui.xforms[p[1].xform as usize];
    assert_eq!(
        (plain.axes, plain.origin),
        ([1.0, 0.0, 0.0, 1.0], [30.0, 0.0])
    );
}

#[test]
fn a_sharp_unskewed_flat_box_is_not_anti_aliased_and_a_skewed_one_is_sheared() {
    let mut app = app();
    let sharp = app.registry.spawn((UiStyleBoxFlat::default(),));
    drawer(&mut app, sharp, [0.0, 0.0, 10.0, 10.0]);
    let skewed = app.registry.spawn((UiStyleBoxFlat {
        skew: [0.5, 0.0],
        ..UiStyleBoxFlat::default()
    },));
    drawer(&mut app, skewed, [0.0, 0.0, 10.0, 20.0]);
    app.update();
    let p = prims(&mut app);
    assert_eq!(p[0].kind_flags & prim_flags::AA, 0);
    assert_ne!(p[1].kind_flags & prim_flags::AA, 0);
    let root = luna_ui::screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let x = ui.xforms[p[1].xform as usize];
    // x' = x - 0.5 (y - 10): the shear about the box's centre.
    assert_eq!(x.axes, [1.0, 0.0, -0.5, 1.0]);
    assert_eq!(x.origin, [5.0, 0.0]);
}
