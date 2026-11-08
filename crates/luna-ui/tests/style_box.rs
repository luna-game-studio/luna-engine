//! Style boxes as data: their defaults, content margins, minimum size, offset and draw rect.

use luna_ecs::{Entity, World};
use luna_ui::style::*;

fn world() -> World {
    let mut w = World::new();
    luna_ui::init(&mut w);
    w
}

fn boxed<C: luna_ecs::Component>(w: &mut World, c: C) -> Entity {
    w.spawn((c,))
}

fn style_box(w: &World, e: Entity) -> StyleBox {
    StyleBox::get(w, e).expect("a style box")
}

#[test]
fn an_empty_box_starts_unset_with_no_offset() {
    let mut w = world();
    let e = boxed(&mut w, UiStyleBoxEmpty::default());
    let b = style_box(&w, e);
    assert_eq!(b.content_margins(), [-1.0; 4]);
    assert_eq!(b.offset(), [0.0, 0.0]);
}

#[test]
fn content_margins_read_back_as_written() {
    let mut w = world();
    let e = boxed(&mut w, UiStyleBoxEmpty::default());
    w.get_mut::<UiStyleBoxEmpty>(e).unwrap().content_margins = [2.0, 3.0, 4.0, 5.0];
    assert_eq!(style_box(&w, e).content_margins(), [2.0, 3.0, 4.0, 5.0]);
    w.get_mut::<UiStyleBoxEmpty>(e).unwrap().content_margins = [10.0; 4];
    assert_eq!(style_box(&w, e).content_margins(), [10.0; 4]);
}

#[test]
fn a_negative_content_margin_falls_back_to_the_box_s_own_margin() {
    let mut w = world();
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
    let mut w = world();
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
    let mut w = world();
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
    let mut w = world();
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
    let mut w = world();
    let tex = w.spawn((luna_ui::UiRect::default(),));
    let e = boxed(&mut w, UiStyleBoxTexture::default());
    for (margins, region, modes, center, modulate) in [
        ([1.0; 4], [1.0; 4], [AXIS_TILE, AXIS_TILE_FIT], false, [0.0; 4]),
        ([2.0; 4], [0.0; 4], [AXIS_TILE_FIT, AXIS_TILE], true, [1.0; 4]),
        ([3.0, 4.0, 5.0, 6.0], [0.0; 4], [AXIS_STRETCH; 2], true, [1.0; 4]),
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
    let mut w = world();
    let e = boxed(&mut w, UiStyleBoxTexture::default());
    w.get_mut::<UiStyleBoxTexture>(e).unwrap().texture_margins = [3.0, 4.0, 5.0, 6.0];
    w.get_mut::<UiStyleBoxTexture>(e).unwrap().content_margins[SIDE_RIGHT] = 1.0;
    let b = style_box(&w, e);
    assert_eq!(b.min_size(), [4.0, 10.0]);
    assert_eq!(b.offset(), [3.0, 4.0]);
}

#[test]
fn a_texture_box_draws_over_its_rect_grown_by_the_expand_margins() {
    let mut w = world();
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
    assert_eq!((f.skew, f.shadow_offset, f.shadow_size), ([0.0; 2], [0.0; 2], 0));
    assert_eq!((f.corner_detail, f.aa_size), (8, 1.0));
    assert!(f.draw_center && f.anti_aliasing && !f.border_blend);
}

#[test]
fn a_flat_box_s_own_margins_are_its_border_widths() {
    let mut w = world();
    let e = boxed(&mut w, UiStyleBoxFlat::default());
    w.get_mut::<UiStyleBoxFlat>(e).unwrap().border_widths = [1, 2, 3, 4];
    let b = style_box(&w, e);
    assert_eq!(b.min_size(), [4.0, 6.0]);
    assert_eq!(b.offset(), [1.0, 2.0]);
}

#[test]
fn a_flat_box_draws_over_its_expanded_rect_merged_with_its_shadow() {
    let mut w = world();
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
    let mut w = world();
    let e = w.spawn((luna_ui::UiRect::default(),));
    assert!(StyleBox::get(&w, e).is_none());
}
