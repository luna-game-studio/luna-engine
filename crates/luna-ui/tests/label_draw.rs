//! What labels draw, on the null backend: where their lines go, which glyphs show and the
//! order of their outline and shadow layers.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{Backend, RendererConfig, RendererModule, Target, UiDrawData, UiPrim};
use luna_ui::text::*;
use luna_ui::*;

fn app() -> App {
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

/// A label at (0, 0) of `size` with its own settings.
fn label(app: &mut App, text: &str, size: [f32; 2]) -> (Entity, Entity) {
    let root = screen_root(&mut app.registry);
    let e = spawn(&mut app.registry, "label", root).unwrap();
    app.registry.get_mut::<UiPlace>(e).unwrap().offsets = [0.0, 0.0, size[0], size[1]];
    let settings = app.registry.spawn((UiLabelSettings::default(),));
    app.registry.get_mut::<UiLabel>(e).unwrap().settings = Some(settings);
    set_text(&mut app.registry, e, text);
    (e, settings)
}

fn edit(app: &mut App, e: Entity, f: impl FnOnce(&mut UiLabel)) {
    f(app.registry.get_mut::<UiLabel>(e).unwrap());
}

/// The screen root's published draw list.
fn ui(app: &mut App) -> UiDrawData {
    let root = screen_root(&mut app.registry).unwrap();
    UiDrawData::read(&app.registry, root)
}

/// The drawn primitives, back to front.
fn prims(app: &mut App) -> Vec<UiPrim> {
    let ui = ui(app);
    ui.order.iter().map(|&i| ui.prims[i as usize]).collect()
}

fn color(p: &UiPrim) -> [f32; 4] {
    luna_renderer::unpack_color(p.c0).map(|c| (c * 100.0).round() / 100.0)
}

/// Top and bottom of the drawn glyphs.
fn extent_y(app: &mut App) -> (f32, f32) {
    let ps = prims(app);
    let top = ps.iter().map(|p| p.rect[1]).fold(f32::MAX, f32::min);
    let bottom = ps.iter().map(|p| p.rect[1] + p.rect[3]).fold(0.0, f32::max);
    (top, bottom)
}

#[test]
fn vertical_alignment_puts_the_lines_at_the_top_centre_or_bottom_or_spreads_them() {
    let mut app = app();
    let (e, _) = label(&mut app, "Ag", [200.0, 100.0]);
    app.update();
    let (top, bottom) = extent_y(&mut app);
    assert!(top < 10.0, "{top}");

    edit(&mut app, e, |l| l.v_align = VALIGN_BOTTOM);
    app.update();
    let (t, b) = extent_y(&mut app);
    assert!(b > 90.0 && b <= 100.0, "{b}");
    assert_eq!(b - t, bottom - top);

    edit(&mut app, e, |l| l.v_align = VALIGN_CENTER);
    app.update();
    let (t, b) = extent_y(&mut app);
    assert!((t + b - 100.0).abs() < 8.0, "{t} {b}");

    set_text(&mut app.registry, e, "A\nA");
    edit(&mut app, e, |l| l.v_align = VALIGN_FILL);
    app.update();
    let (t, b) = extent_y(&mut app);
    assert!(t < 10.0 && b > 90.0, "{t} {b}");
}

#[test]
fn lines_that_do_not_fit_the_height_are_not_drawn_and_the_last_shown_ends_in_an_ellipsis() {
    let mut app = app();
    // One line tall: clipping or trimming lets the label be shorter than its text.
    let (e, _) = label(&mut app, "aaa bbb ccc", [50.0, 30.0]);
    edit(&mut app, e, |l| {
        l.autowrap = AUTOWRAP_WORD;
        l.clip_text = true;
    });
    app.update();
    assert_eq!(prims(&mut app).len(), 3, "the first line");

    edit(&mut app, e, |l| {
        l.clip_text = false;
        l.overrun = OVERRUN_TRIM_ELLIPSIS;
    });
    app.update();
    assert_eq!(prims(&mut app).len(), 4, "aaa and an ellipsis");
}

#[test]
fn skipped_lines_are_not_drawn() {
    let mut app = app();
    let (e, _) = label(&mut app, "a\nbb\nccc", [200.0, 200.0]);
    edit(&mut app, e, |l| l.lines_skipped = 1);
    app.update();
    assert_eq!(prims(&mut app).len(), 5);
    edit(&mut app, e, |l| l.max_lines_visible = 1);
    app.update();
    assert_eq!(prims(&mut app).len(), 2);
}

#[test]
fn visible_characters_after_shaping_draw_the_first_glyphs_and_glyph_modes_a_fraction() {
    let mut app = app();
    let (e, _) = label(&mut app, "abcd", [200.0, 40.0]);
    app.update();
    let all: Vec<f32> = prims(&mut app).iter().map(|p| p.rect[0]).collect();
    edit(&mut app, e, |l| {
        l.visible_characters = 1;
        l.visible_behavior = VC_CHARS_AFTER_SHAPING;
    });
    app.update();
    let xs: Vec<f32> = prims(&mut app).iter().map(|p| p.rect[0]).collect();
    assert_eq!(xs, all[..1]);

    edit(&mut app, e, |l| {
        l.visible_characters = 2;
        l.visible_behavior = VC_GLYPHS_RTL;
    });
    app.update();
    let xs: Vec<f32> = prims(&mut app).iter().map(|p| p.rect[0]).collect();
    assert_eq!(xs, all[2..], "the right half");

    edit(&mut app, e, |l| {
        l.visible_characters = -1;
        l.visible_ratio = 0.75;
        l.visible_behavior = VC_GLYPHS_LTR;
    });
    app.update();
    let xs: Vec<f32> = prims(&mut app).iter().map(|p| p.rect[0]).collect();
    assert_eq!(xs, all[..3]);
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

#[test]
fn shadows_then_stacked_shadows_then_stacked_outlines_then_the_outline_then_the_fill() {
    let mut app = app();
    let (_, s) = label(&mut app, "o", [100.0, 40.0]);
    {
        let s = app.registry.get_mut::<UiLabelSettings>(s).unwrap();
        s.font_color = [1.0; 4];
        s.outline_size = 2.0;
        s.outline_color = RED;
        s.shadow_color = BLUE;
        s.shadow_size = 3.0;
        s.shadow_offset = [4.0, 4.0];
    }
    set_stacked_shadows(
        &mut app.registry,
        s,
        &[
            StackedShadow {
                offset: [6.0, 6.0],
                color: GREEN,
                outline_size: 1.0,
            },
            StackedShadow {
                offset: [8.0, 8.0],
                color: RED,
                outline_size: 0.0,
            },
        ],
    );
    set_stacked_outlines(
        &mut app.registry,
        s,
        &[
            StackedOutline {
                size: 2.0,
                color: GREEN,
            },
            StackedOutline {
                size: 4.0,
                color: BLUE,
            },
        ],
    );
    app.update();
    let ps = prims(&mut app);
    let colors: Vec<[f32; 4]> = ps.iter().map(color).collect();
    assert_eq!(
        colors,
        [
            BLUE,     // shadow outline
            BLUE,     // shadow
            RED,      // last stacked shadow
            GREEN,    // first stacked shadow's outline
            GREEN,    // first stacked shadow
            BLUE,     // outer stacked outline: 2 + 2 + 4
            GREEN,    // inner stacked outline: 2 + 2
            RED,      // outline
            [1.0; 4], // fill
        ]
    );
    let width = |i: usize| ps[i].rect[2];
    assert!(width(5) > width(6) && width(6) > width(7) && width(7) > width(8));
    assert!(ps[1].rect[0] > ps[8].rect[0], "the shadow is offset");
}

#[test]
fn changing_stacked_effects_or_tab_stops_repaints_the_label() {
    let mut app = app();
    let (e, s) = label(&mut app, "a\tb", [200.0, 40.0]);
    app.update();
    assert_eq!(prims(&mut app).len(), 2);
    let outline = StackedOutline {
        size: 2.0,
        color: RED,
    };
    set_stacked_outlines(&mut app.registry, s, &[outline]);
    app.update();
    assert_eq!(prims(&mut app).len(), 4);

    let b = prims(&mut app)[3].rect[0];
    set_tab_stops(&mut app.registry, e, &[150.0]);
    app.update();
    assert!(prims(&mut app)[3].rect[0] > b, "b moved to the stop");
}

#[test]
fn bitmap_font_glyphs_draw_from_their_page_textures() {
    let mut app = app();
    let page = draw::spawn_texture(&mut app.registry, 64, 64, vec![255; 64 * 64 * 4]);
    let font = spawn_font(
        &mut app.registry,
        include_bytes!("../../luna-text/tests/fonts/bitmap.fnt").to_vec(),
    );
    set_font_pages(&mut app.registry, font, &[page]);
    let (_, s) = label(&mut app, "A B", [200.0, 40.0]);
    {
        let s = app.registry.get_mut::<UiLabelSettings>(s).unwrap();
        s.font = Some(font);
        s.font_size = 32.0;
        s.font_color = RED;
    }
    app.update();
    let ps = prims(&mut app);
    assert_eq!(ps.len(), 2, "A and B; the space has no image");
    // Twice the font's 16 pixels: A is 9 x 12 texels, drawn 3 px below the line top.
    assert_eq!(ps[0].rect[2..], [18.0, 24.0]);
    assert_eq!(color(&ps[0]), RED);
    assert!(ps[1].rect[0] > ps[0].rect[0] + 18.0);
}

#[test]
fn fill_alignment_justifies_wrapped_lines_but_not_the_last() {
    let mut app = app();
    let (e, _) = label(&mut app, "a b c d e f g h i j k l", [100.0, 100.0]);
    edit(&mut app, e, |l| {
        l.autowrap = AUTOWRAP_WORD;
        l.h_align = ALIGN_FILL;
    });
    app.update();
    let ps = prims(&mut app);
    let first_line_y = ps[0].rect[1];
    let first: Vec<&UiPrim> = ps.iter().filter(|p| p.rect[1] == first_line_y).collect();
    let right = first
        .iter()
        .map(|p| p.rect[0] + p.rect[2])
        .fold(0.0, f32::max);
    assert!(right > 95.0 && right <= 101.0, "{right}");
    let last = ps.last().unwrap();
    assert!(last.rect[0] < 80.0, "the last line keeps its width");
}

#[test]
fn right_alignment_keeps_clear_of_the_style_box_margin() {
    let mut app = app();
    let (e, _) = label(&mut app, "a", [100.0, 40.0]);
    edit(&mut app, e, |l| l.h_align = ALIGN_RIGHT);
    app.update();
    let flush = prims(&mut app)[0].rect[0];
    let b = app.registry.spawn((style::UiStyleBoxEmpty {
        content_margins: [0.0, 0.0, 10.0, 0.0],
    },));
    style::set_override(
        &mut app.registry,
        e,
        "normal",
        style::ThemeValue::StyleBox(Some(b)),
    )
    .unwrap();
    app.update();
    assert_eq!(prims(&mut app)[0].rect[0], flush - 10.0);
}

#[test]
fn clipped_text_gets_a_clip_entry() {
    let mut app = app();
    let (e, _) = label(&mut app, "clipped", [20.0, 20.0]);
    app.update();
    let clips = ui(&mut app).clips.len();
    edit(&mut app, e, |l| l.clip_text = true);
    app.update();
    let ui = ui(&mut app);
    assert_eq!(ui.clips.len(), clips + 1);
    let x = ui.prims[ui.order[0] as usize].xform;
    assert_ne!(ui.xforms[x as usize].clip, 0);
}
