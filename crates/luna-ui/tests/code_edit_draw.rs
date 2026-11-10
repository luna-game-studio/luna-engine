//! What a code edit draws, on the null backend: line numbers, breakpoint icons, fold icons and
//! folded lines.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim,
};
use luna_ui::widgets::code_edit::*;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

const LINE_NUMBER: [f32; 4] = [0.67, 0.67, 0.67, 0.4];
const BREAKPOINT: [f32; 4] = [0.9, 0.29, 0.3, 1.0];
const FOLDING: [f32; 4] = [0.8, 0.8, 0.8, 0.8];

/// The renderer on the null backend, the UI module and a 300 × 200 code edit with its gutters
/// drawn and lines folding.
fn app(text: &str) -> (App, Entity) {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 400,
            height: 300,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(luna_platform_module::PlatformModule)
        .unwrap();
    set_screen_size(&mut app.registry, [400.0, 300.0], 1.0);
    let root = screen_root(&mut app.registry);
    let e = spawn(&mut app.registry, "code_edit", root).unwrap();
    app.registry.get_mut::<UiPlace>(e).unwrap().offsets = [0.0, 0.0, 300.0, 200.0];
    *app.registry.get_mut::<UiCodeEdit>(e).unwrap() = UiCodeEdit {
        draw_breakpoints: true,
        draw_line_numbers: true,
        draw_fold_gutter: true,
        line_folding: true,
        ..UiCodeEdit::default()
    };
    text_edit(&mut app.registry, e, |t| t.set_text(text)).unwrap();
    app.update();
    app.update();
    (app, e)
}

fn prims(app: &mut App) -> Vec<UiPrim> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    ui.order.iter().map(|&i| ui.prims[i as usize]).collect()
}

fn color(p: &UiPrim) -> [f32; 4] {
    luna_renderer::unpack_color(p.c0).map(|c| (c * 100.0).round() / 100.0)
}

fn glyph(p: &UiPrim) -> bool {
    let k = p.kind_flags & 0xff;
    k == PrimKind::GlyphGray as u32 || k == PrimKind::GlyphMsdf as u32
}

/// The prims drawn in colour `c`, glyphs or not.
fn in_color(app: &mut App, c: [f32; 4], glyphs: bool) -> Vec<UiPrim> {
    (prims(app).into_iter())
        .filter(|p| color(p) == c && glyph(p) == glyphs)
        .collect()
}

#[test]
fn line_numbers_markers_and_fold_icons_draw_in_their_gutters() {
    let (mut app, e) = app("a\n\tb\nc");
    // One digit of each right-aligned number shows.
    let numbers = in_color(&mut app, LINE_NUMBER, true);
    assert_eq!(numbers.len(), 3);
    let text_x = text_edit_rect_at(&app.registry, e, 0, 0)[0];
    assert!(numbers.iter().all(|p| p.rect[0] < text_x));
    // Line 0 can fold.
    assert_eq!(in_color(&mut app, FOLDING, false).len(), 1);
    assert!(in_color(&mut app, BREAKPOINT, false).is_empty());

    code_edit_set_line_marker(&mut app.registry, e, 2, MARKER_BREAKPOINT, true);
    app.update();
    let icons = in_color(&mut app, BREAKPOINT, false);
    assert_eq!(icons.len(), 1);
    let lh = text_edit_line_height(&app.registry, e);
    assert!(icons[0].rect[1] >= 2.0 * lh);

    // Folded, line 1 and its number go; the folded mark shows after line 0.
    text_edit(&mut app.registry, e, |t| t.fold_line(0)).unwrap();
    app.update();
    app.update();
    assert_eq!(in_color(&mut app, LINE_NUMBER, true).len(), 2);
    // The folded icon and the end-of-line mark (opaque).
    assert_eq!(in_color(&mut app, FOLDING, false).len(), 1);
    assert_eq!(in_color(&mut app, [0.8, 0.8, 0.8, 1.0], false).len(), 1);
}
