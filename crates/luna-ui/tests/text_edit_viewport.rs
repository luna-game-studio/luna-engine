//! Text edit viewport: wrapping, the rows that show, scrolling (API, wheel, smooth, keys),
//! fit content, the minimap and positions, in Open Sans SemiBold 16 (the default theme's font)
//! so Godot's "in the default font" rows and columns hold.

use luna_ecs::{Entity, Registry};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::line_edit::PLACEHOLDER_BLOB;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. Donec vasius mattis leo, sed porta ex lacinia bibendum. Nunc bibendum pellentesque.";

fn sized(ui: &mut UiTestApp, w: f32, h: f32) -> Entity {
    let e = ui.spawn("text_edit", ui.root);
    ui.place(e).offsets = [0.0, 0.0, w, h];
    ui.step();
    ui.events();
    e
}

/// An 800 × 600 text edit with 50 lorem lines over an empty one; returns it and its visible
/// rows.
fn lorem(ui: &mut UiTestApp) -> (Entity, usize) {
    let e = sized(ui, 800.0, 600.0);
    text_edit(ui.registry(), e, |t| {
        for _ in 0..50 {
            t.insert_line_at(0, LOREM).unwrap();
        }
    })
    .unwrap();
    ui.step();
    assert_eq!(text_edit_total_rows(ui.registry(), e), 51);
    (e, text_edit_visible_line_count(ui.registry(), e))
}

fn set_wrap(ui: &mut UiTestApp, e: Entity, on: bool) {
    ui.get_mut::<UiTextArea>(e).wrap_mode = if on { WRAP_BOUNDARY } else { WRAP_NONE };
    ui.step();
}

fn first(ui: &mut UiTestApp, e: Entity) -> usize {
    text_edit_first_visible_line(ui.registry(), e).0
}

fn last(ui: &mut UiTestApp, e: Entity) -> (usize, usize) {
    text_edit_last_full_visible_line(ui.registry(), e)
}

fn v(ui: &mut UiTestApp, e: Entity) -> f64 {
    text_edit_v_scroll(ui.registry(), e)
}

fn caret(ui: &mut UiTestApp, e: Entity) -> (usize, usize) {
    text_edit(ui.registry(), e, |t| {
        (t.caret_line(0), t.caret_wrap_index(0))
    })
    .unwrap()
}

/// Moves the main caret to `line`, keeping its x on row `wrap` (Godot's `set_caret_line`
/// without following it).
fn caret_to(ui: &mut UiTestApp, e: Entity, line: i64, wrap: i64) {
    text_edit(ui.registry(), e, |t| t.set_caret_line(line, wrap, 0)).unwrap();
}

#[test]
fn lines_wrap_at_the_width_without_events() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, 800.0, 200.0);
    text_edit(ui.registry(), e, |t| t.set_line(0, LOREM)).unwrap();
    ui.step();
    ui.events();
    let wraps = |ui: &mut UiTestApp| {
        text_edit(ui.registry(), e, |t| {
            (
                t.is_line_wrapped(0),
                t.line_wrap_count(0),
                t.line_wrap_index_at_column(0, 130),
                t.line_wrapped_text(0).len(),
            )
        })
        .unwrap()
    };
    assert_eq!(wraps(&mut ui), (false, 0, 0, 1));

    set_wrap(&mut ui, e, true);
    let kinds: Vec<String> = (ui.events().into_iter())
        .filter(|(ev, _)| ev.source == Some(e))
        .map(|(ev, _)| ui.kind_name(ev.kind))
        .collect();
    for kind in [
        "text_set",
        "text_changed",
        "lines_edited_from",
        "caret_changed",
    ] {
        assert!(!kinds.iter().any(|k| k == kind), "{kind} in {kinds:?}");
    }
    assert_eq!(wraps(&mut ui), (true, 1, 1, 2));

    // Lines and columns that are not there.
    let outside = text_edit(ui.registry(), e, |t| {
        (
            t.is_line_wrapped(1),
            t.line_wrap_count(1),
            t.line_wrap_index_at_column(1, 0),
            t.line_wrap_index_at_column(0, 10000),
            t.line_wrapped_text(1).len(),
        )
    });
    assert_eq!(outside, Some((false, 0, 0, 0, 0)));
}

#[test]
fn a_line_shows_first() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    assert_eq!(first(&mut ui, e), 0);
    assert_eq!(v(&mut ui, e).floor(), 0.0);
    assert_eq!(last(&mut ui, e), (vis - 1, 0));

    set_text_edit_line_as_first_visible(ui.registry(), e, vis, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis);
    assert_eq!(v(&mut ui, e).floor(), vis as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 - 1, 0));

    // Rows that are not there change nothing.
    set_text_edit_line_as_first_visible(ui.registry(), e, 500, 0);
    set_text_edit_line_as_first_visible(ui.registry(), e, 0, 500);
    assert_eq!(first(&mut ui, e), vis);

    set_wrap(&mut ui, e, true);
    assert!(text_edit_total_rows(ui.registry(), e) > 51);
    set_text_edit_line_as_first_visible(ui.registry(), e, 5, 1);
    ui.step();
    assert_eq!(first(&mut ui, e), 5);
    assert_eq!(v(&mut ui, e), 11.0);
    assert_eq!(last(&mut ui, e), (vis - 6, 1));

    set_wrap(&mut ui, e, false);
    assert_eq!(text_edit_total_rows(ui.registry(), e), 51);
    set_text_edit_line_as_first_visible(ui.registry(), e, 0, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), 0);
    assert_eq!(last(&mut ui, e), (vis - 1, 0));
}

#[test]
fn a_line_shows_last() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    set_text_edit_line_as_last_visible(ui.registry(), e, vis * 2, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis);
    assert_eq!(v(&mut ui, e).floor(), vis as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 - 1, 0));

    set_text_edit_line_as_last_visible(ui.registry(), e, 500, 0);
    set_text_edit_line_as_last_visible(ui.registry(), e, 0, 500);
    assert_eq!(first(&mut ui, e), vis);
    assert_eq!(last(&mut ui, e), (vis * 2 - 1, 0));

    set_wrap(&mut ui, e, true);
    set_text_edit_line_as_last_visible(ui.registry(), e, vis + 5, 1);
    ui.step();
    assert_eq!(first(&mut ui, e), 16);
    assert_eq!(v(&mut ui, e).floor(), 32.0);
    assert_eq!(last(&mut ui, e), (vis + 5, 0));
}

#[test]
fn a_line_shows_in_the_middle() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    set_text_edit_line_as_center_visible(ui.registry(), e, vis + vis / 2, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis);
    assert_eq!(v(&mut ui, e), vis as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 - 1, 0));

    set_text_edit_line_as_center_visible(ui.registry(), e, 500, 0);
    set_text_edit_line_as_center_visible(ui.registry(), e, 0, 500);
    assert_eq!(first(&mut ui, e), vis);

    set_wrap(&mut ui, e, true);
    set_text_edit_line_as_center_visible(ui.registry(), e, vis + vis / 2 + 5, 1);
    ui.step();
    assert_eq!(first(&mut ui, e), vis + vis / 2);
    assert_eq!(v(&mut ui, e), (vis * 3) as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 - 1, 1));
}

#[test]
fn scrolling_past_the_end_shows_the_last_line_in_the_middle() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    set_wrap(&mut ui, e, true);
    ui.get_mut::<UiTextArea>(e).scroll_past_end_of_file = true;
    ui.step();
    set_text_edit_line_as_center_visible(ui.registry(), e, 50, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis * 2 + 3);
    assert_eq!(v(&mut ui, e), (vis * 4 + 6) as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 + 8, 0));

    // Turning it off clamps the view to the last page (Godot keeps its first line until the
    // next scroll); the last line shows in part below the second row of line 49.
    ui.get_mut::<UiTextArea>(e).scroll_past_end_of_file = false;
    ui.step();
    let total = text_edit_total_rows(ui.registry(), e) as f64;
    assert!(v(&mut ui, e) > total - vis as f64 - 1.0 && v(&mut ui, e) < total - vis as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 + 7, 1));
}

#[test]
fn the_viewport_follows_the_caret() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    let visible = |ui: &mut UiTestApp| text_edit_is_caret_visible(ui.registry(), e, 0);
    // The inserted lines pushed the caret down to the last line.
    assert!(!visible(&mut ui));
    caret_to(&mut ui, e, (vis + 5) as i64, 0);
    assert!(!visible(&mut ui));
    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert!(visible(&mut ui));
    assert_eq!(first(&mut ui, e), 5);
    assert_eq!(v(&mut ui, e).floor(), 5.0);
    assert_eq!(last(&mut ui, e), (vis - 1 + 5, 0));

    text_edit_center_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis - 5);
    assert_eq!(v(&mut ui, e), (vis - 5) as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 - 6, 0));

    // A caret that shows moves nothing.
    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis - 5);
    assert_eq!(v(&mut ui, e), (vis - 5) as f64);

    // Above.
    caret_to(&mut ui, e, 1, 0);
    ui.step();
    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert!(visible(&mut ui));
    assert_eq!(first(&mut ui, e), 1);
    assert_eq!(v(&mut ui, e).floor(), 1.0);
    assert_eq!(last(&mut ui, e), (vis, 0));
    assert_eq!(caret(&mut ui, e), (1, 0));

    set_text_edit_line_as_first_visible(ui.registry(), e, 0, 0);
    ui.step();
    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), 0);
    assert_eq!(last(&mut ui, e), (vis - 1, 0));
}

#[test]
fn the_viewport_follows_the_caret_through_wrapped_rows() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    caret_to(&mut ui, e, 1, 0);
    set_wrap(&mut ui, e, true);
    assert!(text_edit_total_rows(ui.registry(), e) > 51);

    caret_to(&mut ui, e, (vis + 5) as i64, 1);
    ui.step();
    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis / 2 + 6);
    assert_eq!(v(&mut ui, e).floor(), (vis + vis / 2 + 1) as f64);
    assert_eq!(last(&mut ui, e), (vis + 5, 0));
    assert_eq!(caret(&mut ui, e), (vis + 5, 1));

    text_edit_center_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis);
    assert_eq!(v(&mut ui, e), (vis * 2 + 1) as f64);
    assert_eq!(last(&mut ui, e), (vis * 2 - 11, 1));

    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert_eq!(first(&mut ui, e), vis);
    assert_eq!(last(&mut ui, e), (vis * 2 - 11, 1));

    // Above.
    caret_to(&mut ui, e, 1, 1);
    ui.step();
    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert!(text_edit_is_caret_visible(ui.registry(), e, 0));
    assert_eq!(first(&mut ui, e), 1);
    assert_eq!(v(&mut ui, e), 3.0);
    assert_eq!(last(&mut ui, e), (vis / 2 + 1, 1));
    assert_eq!(caret(&mut ui, e), (1, 1));

    set_text_edit_line_as_first_visible(ui.registry(), e, 0, 0);
    ui.step();
    assert!(text_edit_is_caret_visible(ui.registry(), e, 0));
    assert_eq!(first(&mut ui, e), 0);
    assert_eq!(v(&mut ui, e), 0.0);
    assert_eq!(last(&mut ui, e), (vis - 11, 0));

    text_edit_adjust_viewport_to_caret(ui.registry(), e, 0);
    ui.step();
    assert_eq!(v(&mut ui, e), 0.0);

    set_wrap(&mut ui, e, false);
    assert_eq!(text_edit_total_rows(ui.registry(), e), 51);
    assert_eq!(caret(&mut ui, e), (1, 0));
}

#[test]
fn the_wheel_scrolls_three_rows_smoothly_or_at_once() {
    let mut ui = UiTestApp::new();
    let (e, _) = lorem(&mut ui);
    ui.wheel([10.0, 10.0], [0.0, -1.0]);
    assert_eq!(v(&mut ui, e), 3.0);
    ui.wheel([10.0, 10.0], [0.0, 1.0]);
    assert_eq!(v(&mut ui, e), 0.0);

    // Smoothly: v_scroll_speed rows a second toward the target.
    ui.get_mut::<UiTextArea>(e).scroll_smooth = true;
    set_text_edit_v_scroll_speed(ui.registry(), e, 10.0).unwrap();
    ui.wheel([10.0, 10.0], [0.0, -1.0]);
    let start = v(&mut ui, e);
    assert!(start < 3.0, "{start}");
    ui.advance(0.1);
    assert!(
        (v(&mut ui, e) - start - 1.0).abs() < 1e-6,
        "{}",
        v(&mut ui, e)
    );
    ui.advance(1.0);
    assert_eq!(v(&mut ui, e), 3.0);
    // Turning back stops the scroll and heads the other way.
    set_text_edit_v_scroll_speed(ui.registry(), e, 10000.0).unwrap();
    ui.wheel([10.0, 10.0], [0.0, 1.0]);
    ui.advance(0.1);
    assert_eq!(v(&mut ui, e), 0.0);
}

#[test]
fn a_scroll_speed_under_one_is_refused() {
    let mut ui = UiTestApp::new();
    let (e, _) = lorem(&mut ui);
    let speed = |ui: &mut UiTestApp| ui.get::<UiTextArea>(e).v_scroll_speed;
    set_text_edit_v_scroll_speed(ui.registry(), e, 10.0).unwrap();
    assert_eq!(speed(&mut ui), 10.0);
    assert!(set_text_edit_v_scroll_speed(ui.registry(), e, -1.0).is_err());
    assert!(set_text_edit_v_scroll_speed(ui.registry(), e, 0.0).is_err());
    assert_eq!(speed(&mut ui), 10.0);
    set_text_edit_v_scroll_speed(ui.registry(), e, 1.0).unwrap();
    assert_eq!(speed(&mut ui), 1.0);
}

#[test]
fn scroll_positions_of_missing_rows_are_zero_and_the_sideways_scroll_is_clamped() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    let w = ui.registry();
    assert_eq!(text_edit_scroll_pos_for_line(w, e, 1000, 0), 0.0);
    assert_eq!(text_edit_scroll_pos_for_line(w, e, 1, 100), 0.0);
    assert_eq!(text_edit_scroll_pos_for_line(w, e, 7, 0), 7.0);

    set_text_edit_h_scroll(w, e, -100.0);
    assert_eq!(text_edit_h_scroll(w, e), 0.0);
    set_text_edit_h_scroll(w, e, 10000000.0);
    // Godot gets 307: its shaping of the line comes out a unit wider.
    let h = text_edit_h_scroll(w, e);
    assert!((306.0..=307.0).contains(&h), "{h}");
    let [hb, _] = text_edit_scroll_bars(w, e).unwrap();
    assert_eq!(w.get::<UiMeasure>(hb).unwrap().min[0], 8.0);
    set_text_edit_h_scroll(w, e, -100.0);
    assert_eq!(text_edit_h_scroll(w, e), 0.0);

    assert_eq!(first(&mut ui, e), 0);
    assert_eq!(v(&mut ui, e), 0.0);
    assert_eq!(last(&mut ui, e), (vis - 1, 0));
}

#[test]
fn the_wheel_turned_sideways_scrolls_a_hundred_units() {
    let mut ui = UiTestApp::new();
    let (e, _) = lorem(&mut ui);
    ui.wheel([10.0, 10.0], [1.0, 0.0]);
    assert_eq!(text_edit_h_scroll(ui.registry(), e), 100.0);
    ui.wheel([10.0, 10.0], [-1.0, 0.0]);
    assert_eq!(text_edit_h_scroll(ui.registry(), e), 0.0);
}

#[test]
fn scroll_and_page_keys_move_the_view_and_the_caret() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    assert_eq!(vis, 21);
    caret_to(&mut ui, e, 1, 0);
    grab_focus(ui.registry(), e).unwrap();
    ui.step();
    let check = |ui: &mut UiTestApp, caret_line: usize, first_line: usize, last_line: usize| {
        assert_eq!(caret(ui, e), (caret_line, 0), "caret");
        assert_eq!(first(ui, e), first_line, "first");
        assert_eq!(v(ui, e).floor(), first_line as f64, "v");
        assert_eq!(last(ui, e), (last_line, 0), "last");
    };

    ui.action("ui_text_scroll_down");
    check(&mut ui, 1, 1, vis);
    ui.action("ui_text_scroll_up");
    check(&mut ui, 1, 0, vis - 1);
    // Page down goes to the end of the page, then scrolls.
    ui.action("ui_text_caret_page_down");
    check(&mut ui, 21, 0, vis - 1);
    ui.action("ui_text_caret_page_down");
    check(&mut ui, 41, 20, (vis - 1) * 2);
    ui.action("ui_text_caret_page_up");
    check(&mut ui, 21, 20, (vis - 1) * 2);
    ui.action("ui_text_caret_page_up");
    check(&mut ui, 1, 1, vis);

    ui.action("ui_text_scroll_down");
    check(&mut ui, 2, 2, vis + 1);
    assert_eq!(v(&mut ui, e), 2.0);
    ui.action("ui_text_scroll_up");
    check(&mut ui, 2, 1, vis);
    ui.action("ui_text_caret_page_down");
    check(&mut ui, 22, 1, vis);
    ui.action("ui_text_caret_page_down");
    check(&mut ui, 42, 21, vis * 2 - 1);
    ui.action("ui_text_caret_page_up");
    check(&mut ui, 22, 21, vis * 2 - 1);
    ui.action("ui_text_caret_page_up");
    check(&mut ui, 2, 2, vis + 1);
    assert_eq!(v(&mut ui, e), 2.0);
}

#[test]
fn typing_undo_and_redo_bring_the_caret_into_view() {
    let mut ui = UiTestApp::new();
    let (e, _) = lorem(&mut ui);
    text_edit(ui.registry(), e, |t| {
        t.set_caret_line(0, -1, 0);
        t.set_caret_column(0, 0);
    })
    .unwrap();
    grab_focus(ui.registry(), e).unwrap();
    let at_five = |ui: &mut UiTestApp| {
        set_text_edit_line_as_first_visible(ui.registry(), e, 5, 0);
        ui.step();
        assert_eq!(first(ui, e), 5);
    };
    let act = |ui: &mut UiTestApp, action| {
        let api = ui.app.api(text_edit_api::NAME).unwrap();
        let call = TextEditAction {
            node: Some(e),
            action,
        };
        text_edit_api::action(&api, &mut ui.app.registry, &call).unwrap();
        ui.step();
    };
    at_five(&mut ui);
    ui.text("a");
    assert_eq!(first(&mut ui, e), 0);
    at_five(&mut ui);
    act(&mut ui, ACTION_UNDO);
    assert_eq!(first(&mut ui, e), 0);
    at_five(&mut ui);
    act(&mut ui, ACTION_REDO);
    assert_eq!(first(&mut ui, e), 0);
}

#[test]
fn a_view_lower_than_a_row_still_scrolls_within_the_text() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, 800.0, 32.0);
    text_edit(ui.registry(), e, |t| t.set_text("0\n1\n2")).unwrap();
    ui.step();
    set_text_edit_v_scroll(ui.registry(), e, 100.0);
    assert!(v(&mut ui, e) < 3.0);
}

/// A text edit fitting 40 lines of 70 digits in both directions.
fn fitting(ui: &mut UiTestApp) -> Entity {
    let e = ui.spawn("text_edit", ui.root);
    let ta = ui.get_mut::<UiTextArea>(e);
    (ta.fit_content_width, ta.fit_content_height) = (true, true);
    let line = "0123456789".repeat(7);
    let text = vec![line; 40].join("\n");
    text_edit(ui.registry(), e, |t| t.set_text(&text)).unwrap();
    ui.step();
    e
}

fn bars_shown(ui: &mut UiTestApp, e: Entity) -> [bool; 2] {
    let [h, v] = text_edit_scroll_bars(ui.registry(), e).unwrap();
    [ui.get::<UiCanvas>(h).visible, ui.get::<UiCanvas>(v).visible]
}

#[test]
fn fitting_the_text_needs_no_bars() {
    let mut ui = UiTestApp::new();
    let e = fitting(&mut ui);
    let min = ui.get::<UiMeasure>(e).min;
    assert!(min[0] > 500.0 && min[1] > 40.0 * 20.0, "{min:?}");
    // The node takes its minimum.
    assert_eq!(ui.size(e), min);
    assert_eq!(bars_shown(&mut ui, e), [false, false]);
}

#[test]
fn fitting_beyond_the_maximum_size_shows_the_bars() {
    let mut ui = UiTestApp::new();
    let e = fitting(&mut ui);
    let p = ui.place(e);
    p.max_size = [180.0, 120.0];
    p.offsets = [0.0, 0.0, 180.0, 120.0];
    ui.step();
    assert_eq!(ui.size(e), [180.0, 120.0]);
    assert_eq!(bars_shown(&mut ui, e), [true, true]);
}

#[test]
fn view_options_keep_what_they_are_set_to() {
    let mut ui = UiTestApp::new();
    let e = ui.spawn("text_edit", ui.root);
    ui.step();
    let w = ui.registry();
    let id = w.register_blob(PLACEHOLDER_BLOB);
    w.set_blob(e, id, b"test\nplaceholder".to_vec());
    ui.step();
    let w = ui.registry();
    assert_eq!(w.blob(e, id), Some(&b"test\nplaceholder"[..]));
    assert_eq!(text::text(w, e), "");
    assert_eq!(text_edit_buffer(w, e).unwrap().line_count(), 1);
    assert_eq!(text_edit_last_full_visible_line(w, e), (0, 0));

    let ta = ui.get_mut::<UiTextArea>(e);
    ta.highlight_current_line = true;
    ta.highlight_all_occurrences = true;
    ta.draw_control_chars = true;
    ta.draw_tabs = true;
    ta.draw_spaces = true;
    ta.minimap_draw = true;
    ta.minimap_width = -1;
    ui.step();
    let ta = ui.get::<UiTextArea>(e);
    let toggles = [
        ta.highlight_current_line,
        ta.highlight_all_occurrences,
        ta.draw_control_chars,
        ta.draw_tabs,
        ta.draw_spaces,
        ta.minimap_draw,
    ];
    assert_eq!(toggles, [true; 6]);
    assert_eq!(ta.minimap_width, -1);
    ui.get_mut::<UiTextArea>(e).minimap_width = 1000;
    ui.step();
    assert_eq!(ui.get::<UiTextArea>(e).minimap_width, 1000);
}

#[test]
fn positions_map_to_words_lines_and_columns() {
    let mut ui = UiTestApp::new();
    let e = sized(&mut ui, 800.0, 200.0);
    let w = ui.registry();
    assert_eq!(text_edit_rect_at(w, e, 0, 0)[..2], [0.0, 0.0]);
    text_edit(w, e, |t| t.set_line(0, "A")).unwrap();
    ui.step();
    assert!(text_edit_rect_at(ui.registry(), e, 0, 1)[0] > 0.0);

    let w = ui.registry();
    text_edit(w, e, |t| {
        t.clear();
        t.set_line(0, LOREM);
    })
    .unwrap();
    ui.step();
    let w = ui.registry();
    let pos = |w: &mut Registry, l, c| text_edit_pos_at(w, e, l, c);
    let p = pos(w, 0, 1);
    assert_eq!(text_edit_word_at(w, e, p), "Lorem");
    let p = pos(w, 0, 9);
    assert_eq!(text_edit_word_at(w, e, p), "ipsum");

    // Columns and lines that are not there, and a column out of view.
    assert_eq!(pos(w, 0, 500), [-1.0, -1.0]);
    assert_eq!(pos(w, 2, 0), [-1.0, -1.0]);
    assert_eq!(pos(w, 2, 500), [-1.0, -1.0]);
    assert_eq!(pos(w, 0, LOREM.len() - 1), [-1.0, -1.0]);

    let start = pos(w, 0, 0);
    let end = pos(w, 0, 104);
    let at = |w: &mut Registry, dx: f32, dy: f32, clamp_line| {
        text_edit_line_column_at(w, e, [end[0] + dx, end[1] + dy], clamp_line, true)
    };
    assert_eq!(
        text_edit_line_column_at(w, e, start, true, true),
        Some((0, 0))
    );
    assert_eq!(at(w, 0.0, 0.0, true), Some((0, 103)));
    assert_eq!(at(w, -100.0, 0.0, false), Some((0, 88)));
    assert_eq!(at(w, 0.0, 100.0, false), None);
    assert_eq!(at(w, -100.0, 100.0, false), None);
    assert_eq!(at(w, 0.0, -100.0, false), Some((0, 103)));
    assert_eq!(at(w, -100.0, -100.0, false), Some((0, 88)));
    assert_eq!(at(w, -100.0, 0.0, true), Some((0, 88)));
    assert_eq!(at(w, 0.0, 100.0, true), Some((0, 140)));
    assert_eq!(at(w, -100.0, 100.0, true), Some((0, 140)));
    assert_eq!(at(w, 0.0, -100.0, true), Some((0, 103)));
    assert_eq!(at(w, -100.0, -100.0, true), Some((0, 88)));
}

#[test]
fn the_minimap_maps_heights_to_lines() {
    let mut ui = UiTestApp::new();
    let (e, _) = lorem(&mut ui);
    ui.get_mut::<UiTextArea>(e).minimap_draw = true;
    ui.step();
    let w = ui.registry();
    // 600 less the margins and the sideways bar, 3 units a row.
    let rows = text_edit_minimap_visible_lines(w, e);
    assert!((180..=200).contains(&rows), "{rows}");
    // All 51 lines fit: a line every 3 units from the top margin.
    let top = text_edit_rect_at(w, e, 0, 0)[1];
    assert_eq!(text_edit_minimap_line_at(w, e, [790.0, top + 1.0]), 0);
    assert_eq!(
        text_edit_minimap_line_at(w, e, [790.0, top + 3.0 * 10.0 + 1.0]),
        10
    );
    assert_eq!(
        text_edit_minimap_line_at(w, e, [790.0, top + 3.0 * 50.0 + 1.0]),
        50
    );
    assert_eq!(text_edit_minimap_line_at(w, e, [790.0, 590.0]), 50);
}

#[test]
fn a_minimap_click_scrolls_to_centre_the_line() {
    let mut ui = UiTestApp::new();
    let (e, vis) = lorem(&mut ui);
    ui.get_mut::<UiTextArea>(e).minimap_draw = true;
    ui.step();
    let top = text_edit_rect_at(ui.registry(), e, 0, 0)[1];
    ui.click([790.0, top + 3.0 * 25.0 + 1.0]);
    // Line 25 in the middle: half a page above it.
    assert_eq!(first(&mut ui, e), 25 - vis / 2 + 1);
    // A press on the lines that show drags the view.
    let y = top + 3.0 * 30.0 + 1.0;
    ui.mouse_button([790.0, y], luna_platform::MouseButton::Left, true);
    let before = v(&mut ui, e);
    ui.mouse_motion([790.0, y + 30.0]);
    assert!(v(&mut ui, e) > before);
    ui.mouse_button([790.0, y + 30.0], luna_platform::MouseButton::Left, false);
}
