//! What a text edit draws, on the null backend: its box, selections and carets, the current
//! line, line backgrounds, gutters, search results, the highlighter's colours, the blinking
//! caret and the IME composition.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim,
};
use luna_ui::widgets::line_edit::UiTextEdit;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

/// The renderer on the null backend, the UI module and a 300 × 200 text edit.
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
    let e = spawn(&mut app.registry, "text_edit", root).unwrap();
    app.registry.get_mut::<UiPlace>(e).unwrap().offsets = [0.0, 0.0, 300.0, 200.0];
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

fn of(app: &mut App, kind: PrimKind) -> Vec<UiPrim> {
    let ps = prims(app);
    ps.into_iter()
        .filter(|p| p.kind_flags & 0xff == kind as u32)
        .collect()
}

fn color(p: &UiPrim) -> [f32; 4] {
    luna_renderer::unpack_color(p.c0).map(|c| (c * 100.0).round() / 100.0)
}

fn boxes_of(app: &mut App, c: [f32; 4]) -> Vec<[f32; 4]> {
    let ps = of(app, PrimKind::Box);
    ps.iter()
        .filter(|p| color(p) == c)
        .map(|p| p.rect)
        .collect()
}

fn glyphs(app: &mut App) -> Vec<UiPrim> {
    let ps = prims(app);
    let glyph = |p: &UiPrim| {
        let k = p.kind_flags & 0xff;
        k == PrimKind::GlyphGray as u32
            || k == PrimKind::GlyphMsdf as u32
            || k == PrimKind::GlyphLcd as u32
            || k == PrimKind::Image as u32
    };
    ps.into_iter().filter(glyph).collect()
}

fn area(app: &mut App, e: Entity) -> &mut UiTextArea {
    app.registry.get_mut::<UiTextArea>(e).unwrap()
}

#[test]
fn the_selection_and_the_caret_draw_while_focused_and_the_caret_blinks() {
    let (mut app, e) = app("hello\nworld");
    area(&mut app, e).caret_blink = true;
    let before = of(&mut app, PrimKind::Box).len();
    grab_focus(&mut app.registry, e).unwrap();
    text_edit(&mut app.registry, e, |t| t.select((0, 1), (0, 3), 0));
    app.update();
    // The selection and the caret, in two halves inside the word (as Godot draws it).
    let shown = of(&mut app, PrimKind::Box).len();
    assert_eq!(shown, before + 3);
    // Half a blink later the caret is hidden, then back.
    let interval = app
        .registry
        .get::<UiTextArea>(e)
        .unwrap()
        .caret_blink_interval as f64;
    let mut time = luna_platform::Time::new(luna_platform::Instant::now());
    let mut wait = |app: &mut App, secs: f64| {
        time.elapsed += std::time::Duration::from_secs_f64(secs);
        time.frame += 1;
        let frame = luna_platform_module::PlatformFrame {
            events: vec![],
            time,
        };
        luna_platform_module::hand(&app.registry, frame);
        app.update();
    };
    // The clock runs from the platform frames from now on; the caret shows at first.
    wait(&mut app, 0.0);
    wait(&mut app, interval + 0.05);
    assert_eq!(of(&mut app, PrimKind::Box).len(), shown - 2);
    wait(&mut app, interval);
    assert_eq!(of(&mut app, PrimKind::Box).len(), shown);
}

#[test]
fn line_backgrounds_and_the_current_line_fill_their_rows() {
    let (mut app, e) = app("one\ntwo\nthree");
    let lh = text_edit_line_height(&app.registry, e);
    assert!(set_text_edit_line_background(&mut app.registry, e, 1, RED));
    app.update();
    let red = boxes_of(&mut app, RED);
    assert_eq!(red.len(), 1);
    let [x, y, w, h] = red[0];
    assert!(x > 0.0 && w > 200.0, "{:?}", red[0]);
    assert_eq!(h, lh);
    let first = text_edit_rect_at(&app.registry, e, 0, 0)[1];
    assert_eq!(y, first + lh);

    // The current line spans the row from the left edge.
    let before = of(&mut app, PrimKind::Box).len();
    area(&mut app, e).highlight_current_line = true;
    text_edit(&mut app.registry, e, |t| t.set_caret_line(2, -1, 0));
    app.update();
    let boxes = of(&mut app, PrimKind::Box);
    assert_eq!(boxes.len(), before + 1);
    let row = boxes
        .iter()
        .find(|p| p.rect[1] == first + 2.0 * lh && p.rect[0] == 0.0);
    assert!(row.is_some(), "{boxes:?}");
}

#[test]
fn string_gutters_draw_each_lines_text() {
    let (mut app, e) = app("one\ntwo");
    let before = glyphs(&mut app).len();
    let g = text_edit_add_gutter(&mut app.registry, e, -1).unwrap();
    assert!(set_text_edit_line_gutter(&mut app.registry, e, 1, g, |c| {
        c.text = "42".into();
        c.color = GREEN;
    }));
    app.update();
    app.update();
    let gs = glyphs(&mut app);
    assert_eq!(gs.len(), before + 2);
    let green: Vec<_> = gs.iter().filter(|p| color(p) == GREEN).collect();
    assert_eq!(green.len(), 2);
    // Left of the text, which moved right by the gutter.
    let text_x = text_edit_rect_at(&app.registry, e, 0, 0)[0];
    assert!(green.iter().all(|p| p.rect[0] < text_x));
}

#[test]
fn search_results_and_occurrences_are_highlighted() {
    let (mut app, e) = app("cat dog cat\ncatalog");
    let before = of(&mut app, PrimKind::Box).len();
    let blob = app.registry.register_blob(SEARCH_TEXT_BLOB);
    app.registry.set_blob(e, blob, b"cat".to_vec());
    app.update();
    // Three matches, each filled and outlined.
    assert_eq!(of(&mut app, PrimKind::Box).len(), before + 6);
    area(&mut app, e).search_flags = luna_text::SEARCH_WHOLE_WORDS;
    app.update();
    assert_eq!(of(&mut app, PrimKind::Box).len(), before + 4);
    app.registry.set_blob(e, blob, vec![]);

    // Occurrences of the selected word: whole words, case matched.
    area(&mut app, e).highlight_all_occurrences = true;
    text_edit(&mut app.registry, e, |t| t.select((0, 0), (0, 3), 0));
    app.update();
    // The selection and two occurrences (not "catalog").
    assert_eq!(of(&mut app, PrimKind::Box).len(), before + 3);
}

#[test]
fn the_highlighter_colours_the_text_from_each_column() {
    let (mut app, e) = app("let x = 1;");
    let mut runs = Vec::new();
    for (col, c) in [(0u32, RED), (4, GREEN)] {
        runs.extend([0u32, col].map(u32::to_le_bytes).concat());
        runs.extend(c.map(|v| v.to_bits().to_le_bytes()).concat());
    }
    let blob = app.registry.register_blob(HIGHLIGHTS_BLOB);
    app.registry.set_blob(e, blob, runs);
    app.update();
    let colors: Vec<[f32; 4]> = glyphs(&mut app).iter().map(color).collect();
    // "let" in red, "x = 1;" in green (spaces draw no glyph).
    assert_eq!(colors.iter().filter(|&&c| c == RED).count(), 3);
    assert_eq!(colors.iter().filter(|&&c| c == GREEN).count(), 4);
}

#[test]
fn the_composition_draws_at_the_caret_underlined() {
    let (mut app, e) = app("ab");
    grab_focus(&mut app.registry, e).unwrap();
    text_edit(&mut app.registry, e, |t| t.set_caret_column(1, 0));
    app.update();
    let before = glyphs(&mut app);
    let b_x = before.iter().map(|p| p.rect[0]).fold(0.0, f32::max);
    use luna_platform::{Ime, InputEvent, Instant, Time};
    let preedit = Ime::Preedit {
        text: "xy".into(),
        cursor: Some((2, 2)),
    };
    let frame = luna_platform_module::PlatformFrame {
        events: vec![InputEvent::Ime(Ime::Start), InputEvent::Ime(preedit)],
        time: Time::new(Instant::now()),
    };
    luna_platform_module::hand(&app.registry, frame);
    app.update();
    app.update();
    let after = glyphs(&mut app);
    assert_eq!(after.len(), before.len() + 2);
    // "b" moved right past the composition.
    let moved = after.iter().map(|p| p.rect[0]).fold(0.0, f32::max);
    assert!(moved > b_x, "{moved} > {b_x}");
    assert!(app.registry.get::<UiTextEdit>(e).unwrap().editable);
}
