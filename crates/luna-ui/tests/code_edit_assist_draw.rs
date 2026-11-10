//! What a code edit's assistance draws, on the null backend: the completion popup over the
//! text, the code hint box and the line length guidelines.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim,
};
use luna_ui::widgets::code_edit::*;
use luna_ui::widgets::code_edit_assist::*;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

const SELECTED: [f32; 4] = [0.26, 0.26, 0.27, 1.0];
const GUIDELINE: [f32; 4] = [0.3, 0.5, 0.8, 0.1];
const OPTION: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// The renderer on the null backend, the UI module and a focused 300 × 200 code edit holding
/// `i` with completion on.
fn app() -> (App, Entity) {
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
    app.registry
        .get_mut::<UiCodeEdit>(e)
        .unwrap()
        .code_completion = true;
    text_edit(&mut app.registry, e, |t| t.insert_text_at_caret("i", None)).unwrap();
    app.update();
    input::grab_focus(&mut app.registry, e).unwrap();
    app.update();
    (app, e)
}

fn set_blob(app: &mut App, e: Entity, name: &str, bytes: &[u8]) {
    let id = app.registry.register_blob(name);
    app.registry.set_blob(e, id, bytes.to_vec());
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

fn in_color(app: &mut App, c: [f32; 4], glyphs: bool) -> Vec<UiPrim> {
    (prims(app).into_iter())
        .filter(|p| color(p) == c && glyph(p) == glyphs)
        .collect()
}

#[test]
fn the_popup_draws_its_rows_over_the_text_below_the_caret() {
    let (mut app, e) = app();
    assert!(in_color(&mut app, SELECTED, false).is_empty());
    let options = "0\t1024\titem_0.\titem_0\n3\t1024\titem_1.\titem_1\n";
    set_blob(&mut app, e, COMPLETION_OPTIONS_BLOB, options.as_bytes());
    app.update();
    app.update();
    let selected = in_color(&mut app, SELECTED, false);
    assert_eq!(selected.len(), 1);
    let [_, y, _, lh] = text_edit_rect_at(&app.registry, e, 0, 1);
    assert!(
        selected[0].rect[1] >= y + lh - 1.0,
        "below the caret's line"
    );
    // Each option's text, in its (default white) colour, after the text's glyph.
    let rows = in_color(&mut app, OPTION, true);
    assert_eq!(rows.len(), 14);
    let order = prims(&mut app);
    let text = order
        .iter()
        .position(|p| glyph(p) && color(p) != OPTION)
        .unwrap();
    let popup = order.iter().position(|p| color(p) == SELECTED).unwrap();
    assert!(text < popup, "the popup draws over the text");

    // Closed, it goes.
    let api = app.api(code_edit_api::NAME).unwrap();
    let cancel = CodeEditCompletion {
        node: Some(e),
        op: COMPLETION_CANCEL,
        index: 0,
    };
    code_edit_api::completion(&api, &mut app.registry, &cancel).unwrap();
    app.update();
    assert!(in_color(&mut app, SELECTED, false).is_empty());
    assert!(in_color(&mut app, OPTION, true).is_empty());
}

#[test]
fn the_code_hint_and_guidelines_draw() {
    let (mut app, e) = app();
    let before = prims(&mut app).len();
    set_blob(
        &mut app,
        e,
        CODE_HINT_BLOB,
        "f(\u{ffff}a\u{ffff})".as_bytes(),
    );
    app.update();
    app.update();
    // The panel, the parameter's underline and highlight, and the hint's four glyphs.
    assert!(prims(&mut app).len() >= before + 4);

    let columns: Vec<u8> = [1u32, 2, 400]
        .iter()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    set_blob(&mut app, e, GUIDELINES_BLOB, &columns);
    app.update();
    app.update();
    // The first in the guideline colour, the next fainter, the one past the edge not at all.
    let lines = in_color(&mut app, GUIDELINE, false);
    assert_eq!(lines.len(), 1);
    assert_eq!(in_color(&mut app, [0.3, 0.5, 0.8, 0.06], false).len(), 1);
}
