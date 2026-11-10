//! Rich text labels: Godot's `test_rich_text_label.cpp` (fit content with custom minimum and
//! maximum sizes), BBCode or plain text, the push / pop API, scrolling and following, the
//! `finished` event, keys, the API table and the drawn glyph colours.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, unpack_color,
};
use luna_ui::testing::UiTestApp;
use luna_ui::text::*;
use luna_ui::widgets::range::UiRange;
use luna_ui::*;

const LONG: &str = "This is a long text that should be wrapped and exceeds minimum size.";

const AUTOWRAPS: [u8; 3] = [AUTOWRAP_ARBITRARY, AUTOWRAP_WORD, AUTOWRAP_WORD_SMART];

fn rich(ui: &mut UiTestApp, text: &str) -> Entity {
    let root = ui.root;
    let e = ui.spawn("rich_text_label", root);
    assert!(set_text(ui.registry(), e, text));
    e
}

fn sized(ui: &mut UiTestApp, text: &str, size: [f32; 2]) -> Entity {
    let e = rich(ui, text);
    set_size(ui.registry(), e, size, false).unwrap();
    ui.step();
    e
}

fn lines(n: usize) -> String {
    (0..n)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn bar(ui: &mut UiTestApp, e: Entity) -> (Entity, UiRange, bool) {
    let b = rich_text_scroll_bar(ui.registry(), e).unwrap();
    let visible = ui.get::<UiCanvas>(b).visible;
    (b, ui.get::<UiRange>(b), visible)
}

#[test]
fn custom_minimum_size_with_fit_content() {
    // Godot `test_rich_text_label.cpp:43`.
    let mut ui = UiTestApp::new();
    let e = rich(&mut ui, "");
    ui.get_mut::<UiRichText>(e).fit_content = true;
    ui.place(e).min_size = [50.0, 0.0];
    ui.get_mut::<UiRichText>(e).autowrap = AUTOWRAP_OFF;
    set_text(ui.registry(), e, LONG);
    ui.step();
    assert!(ui.size(e)[0] > 50.0, "autowrap off: {:?}", ui.size(e));
    for mode in AUTOWRAPS {
        ui.get_mut::<UiRichText>(e).autowrap = mode;
        ui.step();
        assert_eq!(ui.size(e)[0], 50.0, "autowrap {mode}");
    }
}

#[test]
fn sizing_with_fit_content() {
    // Godot `test_rich_text_label.cpp:85`.
    let mut ui = UiTestApp::new();
    let e = rich(&mut ui, "");
    ui.get_mut::<UiRichText>(e).fit_content = true;
    ui.place(e).max_size = [50.0, -1.0];
    ui.place(e).min_size = [25.0, 0.0];
    ui.get_mut::<UiRichText>(e).autowrap = AUTOWRAP_OFF;
    set_text(ui.registry(), e, LONG);
    ui.step();
    for mode in [AUTOWRAP_OFF].into_iter().chain(AUTOWRAPS) {
        ui.get_mut::<UiRichText>(e).autowrap = mode;
        ui.step();
        let w = ui.size(e)[0];
        assert!(w > 25.0 && w <= 50.0, "autowrap {mode}: {w}");
    }
}

#[test]
fn fit_content_grows_with_the_text_and_wraps_at_the_width() {
    let mut ui = UiTestApp::new();
    let e = rich(&mut ui, "one");
    ui.get_mut::<UiRichText>(e).fit_content = true;
    set_size(ui.registry(), e, [80.0, 0.0], false).unwrap();
    ui.step();
    let one = ui.size(e)[1];
    assert!(one > 0.0);
    set_text(ui.registry(), e, LONG);
    ui.step();
    let state = ui.get::<UiRichTextState>(e);
    assert!(state.lines > 3, "{}", state.lines);
    assert_eq!(ui.size(e)[1], state.content[1]);
}

#[test]
fn bbcode_tags_are_parsed_only_with_bbcode_on() {
    let mut ui = UiTestApp::new();
    let e = rich(&mut ui, "[b]bold[/b] [color=red]red[/color]");
    ui.step();
    let parsed = |ui: &mut UiTestApp| rich_text_parsed_text(ui.registry(), e).unwrap();
    assert_eq!(parsed(&mut ui), "[b]bold[/b] [color=red]red[/color]");
    ui.get_mut::<UiRichText>(e).bbcode = true;
    ui.step();
    assert_eq!(parsed(&mut ui), "bold red");
    assert_eq!(ui.get::<UiRichTextState>(e).chars, 8);
}

#[test]
fn the_push_and_pop_api_appends_to_the_document() {
    let mut ui = UiTestApp::new();
    let e = rich(&mut ui, "start");
    ui.get_mut::<UiRichText>(e).bbcode = true;
    ui.step();
    rich_text_edit(ui.registry(), e, |d| {
        d.add_newline();
        d.push_color([0.0, 1.0, 0.0, 1.0]);
        d.add_text("green");
        d.pop();
    })
    .unwrap();
    rich_text_append(ui.registry(), e, "[i]more[/i]").unwrap();
    ui.step();
    assert_eq!(
        rich_text_parsed_text(ui.registry(), e).unwrap(),
        "start\ngreenmore"
    );
    assert_eq!(ui.get::<UiRichTextState>(e).paragraphs, 2);
    // Setting the text again replaces what the API built.
    set_text(ui.registry(), e, "fresh");
    ui.step();
    assert_eq!(rich_text_parsed_text(ui.registry(), e).unwrap(), "fresh");
    let root = ui.root;
    assert!(rich_text_edit(ui.registry(), root, |_| ()).is_err());
}

#[test]
fn text_taller_than_the_label_shows_the_scroll_bar() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, &lines(40), [200.0, 100.0]);
    let (b, r, visible) = bar(&mut ui, e);
    assert!(visible);
    let state = ui.get::<UiRichTextState>(e);
    assert_eq!(r.max as f32, state.content[1]);
    assert_eq!(r.page, 100.0);
    assert_eq!(r.value, 0.0);
    let bw = ui.size(b)[0];
    assert!(bw > 0.0);
    assert_eq!(ui.position(b), [200.0 - bw, 0.0]);
    assert_eq!(state.wrap, 200.0 - bw, "lines wrap beside the bar");
    let short = sized(&mut ui, "short", [200.0, 100.0]);
    assert!(!bar(&mut ui, short).2);
    ui.get_mut::<UiRichText>(e).scroll_active = false;
    ui.step();
    assert!(!bar(&mut ui, e).2, "no bar without scrolling");
}

#[test]
fn the_wheel_scrolls_by_a_sixteenth_of_a_page_per_line() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, &lines(40), [200.0, 100.0]);
    ui.wheel([50.0, 50.0], [0.0, -2.0]);
    ui.step();
    let (_, r, _) = bar(&mut ui, e);
    // 12.5, rounded to the bar's step of 1.
    assert_eq!(r.value, 13.0);
    assert_eq!(ui.get::<UiRichTextState>(e).scroll, r.value as f32);
    ui.wheel([50.0, 50.0], [0.0, 1.0]);
    ui.step();
    assert_eq!(bar(&mut ui, e).1.value, 7.0, "13 - 6.25, rounded");
}

#[test]
fn following_keeps_the_end_in_view_until_scrolled_away() {
    let mut ui = UiTestApp::new();
    let e = rich(&mut ui, &lines(40));
    ui.get_mut::<UiRichText>(e).scroll_following = true;
    set_size(ui.registry(), e, [200.0, 100.0], false).unwrap();
    ui.step();
    let at_end = |ui: &mut UiTestApp| {
        let (_, r, _) = bar(ui, e);
        r.value == r.max - r.page
    };
    assert!(at_end(&mut ui));
    rich_text_append(ui.registry(), e, "\nmore\nand more").unwrap();
    ui.step();
    assert!(at_end(&mut ui), "follows new text");
    let b = rich_text_scroll_bar(ui.registry(), e).unwrap();
    widgets::range::set_value(ui.registry(), b, 0.0).unwrap();
    ui.step();
    rich_text_append(ui.registry(), e, "\nyet more").unwrap();
    ui.step();
    assert_eq!(
        bar(&mut ui, e).1.value,
        0.0,
        "stays where the reader scrolled"
    );
}

#[test]
fn scrolling_to_lines_and_paragraphs() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, &lines(40), [200.0, 100.0]);
    rich_text_scroll_to_paragraph(ui.registry(), e, 10).unwrap();
    let p10 = rich_text_read(ui.registry(), e, |_, l| l.paragraph_offset(10)).unwrap();
    assert_eq!(bar(&mut ui, e).1.value as f32, p10);
    rich_text_scroll_to_line(ui.registry(), e, 0).unwrap();
    assert_eq!(bar(&mut ui, e).1.value, 0.0);
    rich_text_scroll_to_paragraph(ui.registry(), e, 999).unwrap();
    let (_, r, _) = bar(&mut ui, e);
    assert_eq!(r.value, r.max - r.page);
}

#[test]
fn page_and_end_keys_scroll_the_focused_label() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, &lines(40), [200.0, 100.0]);
    // Focusable only for accessibility by default.
    assert!(grab_focus(ui.registry(), e).is_err());
    ui.get_mut::<UiFocus>(e).mode = FOCUS_ALL;
    grab_focus(ui.registry(), e).unwrap();
    ui.step();
    ui.action("ui_page_down");
    ui.step();
    assert_eq!(bar(&mut ui, e).1.value, 100.0);
    ui.action("ui_end");
    ui.step();
    let (_, r, _) = bar(&mut ui, e);
    assert_eq!(r.value, r.max - r.page);
    ui.action("ui_home");
    ui.step();
    assert_eq!(bar(&mut ui, e).1.value, 0.0);
}

#[test]
fn finished_is_emitted_when_the_text_is_laid_out() {
    let mut ui = UiTestApp::new();
    let e = rich(&mut ui, "hello");
    ui.step();
    assert_eq!(ui.take(&["finished"]), vec![("finished".into(), e)]);
    ui.step();
    assert!(ui.take(&["finished"]).is_empty(), "nothing changed");
    set_text(ui.registry(), e, "again");
    ui.step();
    assert_eq!(ui.take(&["finished"]).len(), 1);
}

#[test]
fn the_api_table_appends_and_scrolls() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, &lines(40), [200.0, 100.0]);
    let api = ui.app.api(rich_text_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let id = w.register_blob(RICH_APPEND_BLOB);
    w.set_blob(e, id, b"\nappended".to_vec());
    let node = RichTextNode { node: Some(e) };
    rich_text_api::append_text(&api, &mut *w, &node).unwrap();
    assert!(
        rich_text_parsed_text(w, e)
            .unwrap()
            .ends_with("line 39\nappended")
    );
    let to = RichTextScrollTo {
        node: Some(e),
        index: 5,
        paragraph: 1,
    };
    rich_text_api::scroll_to(&api, &mut *w, &to).unwrap();
    let p5 = rich_text_read(w, e, |_, l| l.paragraph_offset(5)).unwrap();
    let b = rich_text_scroll_bar(w, e).unwrap();
    assert_eq!(w.get::<UiRange>(b).unwrap().value as f32, p5);
    let pop = RichTextPop {
        node: Some(e),
        mode: 2,
    };
    rich_text_api::pop(&api, &mut *w, &pop).unwrap();
    rich_text_api::clear(&api, &mut *w, &node).unwrap();
    assert_eq!(rich_text_parsed_text(w, e).unwrap(), "");
    let root = RichTextNode {
        node: Some(ui.root),
    };
    let missing = rich_text_api::clear(&api, &mut *w, &root);
    assert_eq!(missing.err(), Some(luna_abi::status::NOT_FOUND));
}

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

/// The colours of the drawn glyphs, runs of one colour once.
fn glyph_colors(app: &mut App) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let glyphs = prims.filter(|p| p.kind_flags & 0xff == PrimKind::GlyphGray as u32);
    let mut out: Vec<[f32; 4]> = glyphs
        .map(|p| unpack_color(p.c0).map(|c| (c * 100.0).round() / 100.0))
        .collect();
    out.dedup();
    out
}

#[test]
fn glyphs_draw_in_the_colour_of_their_tags() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let w = &mut app.registry;
    let e = spawn(w, "rich_text_label", Some(root)).unwrap();
    set_size(w, e, [190.0, 100.0], false).unwrap();
    w.get_mut::<UiRichText>(e).unwrap().bbcode = true;
    set_text(w, e, "a[color=red]b[/color][ol]c[/ol]");
    app.update();
    let white = [1.0; 4];
    let red = [1.0, 0.0, 0.0, 1.0];
    // The list prefix "1." takes its row's colour.
    assert_eq!(glyph_colors(&mut app), vec![white, red, white]);
}
