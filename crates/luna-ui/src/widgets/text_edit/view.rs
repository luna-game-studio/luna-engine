//! The view of a text edit (Godot's TextEdit viewport): rows, scrolling and positions.
//!
//! Lines break into rows when `UiTextArea::wrap_mode` asks (at the width the text has beside
//! the gutters, the minimap and the vertical bar). The scroll position is the `UiRange::value`
//! of the scroll bar parts `v_scroll` (rows; the fraction is a part of a row) and `h_scroll`
//! (units). After each layout `luna.ui` shows the bars the text needs, places them and keeps
//! the rows that show, which drawing and [`text_edit_rect_at`] read (as Godot's draw cache).
//! The wheel scrolls three rows (Alt fifteen, Shift sideways), smoothly while `scroll_smooth`;
//! the minimap scrolls to the line clicked or drags the view.

use std::ops::Range;

use luna_ecs::{Entity, Registry};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_PAN, INPUT_WHEEL, InputEvent, KeyboardState, MOD_ALT, MOD_CTRL,
    MOD_META, MOD_SHIFT, PLATFORM,
};
use luna_text::{
    BreakFlags, ColumnMetrics, GlyphFlags, LineMetrics, MultilineEdit, ShapedText, Wrap,
};

use super::{AreaState, UiTextArea, WRAP_NONE, edit_caused, with_area};
use crate::events::{CAUSE_AGENT, CAUSE_API, CAUSE_POINTER};
use crate::style::{DATA_CONSTANT, DATA_STYLEBOX, StyleBox, value};
use crate::text::UiLabel;
use crate::widgets::line_edit::UiTextEdit;
use crate::widgets::range::{self, UiRange};
use crate::*;

/// Part name of the label a text edit draws its text with.
pub const TEXT_EDIT_TEXT_PART: &str = "text";
/// Part names of a text edit's scroll bars.
pub const TEXT_EDIT_V_SCROLL_PART: &str = "v_scroll";
pub const TEXT_EDIT_H_SCROLL_PART: &str = "h_scroll";

/// A minimap row: Godot's minimap chars are 2 units high with 1 unit between rows.
const MINIMAP_ROW: f32 = 3.0;
/// Rows a second a smooth scroll started on the minimap moves.
const MINIMAP_SPEED: f64 = 3000.0;

/// A row that shows: its line, which row of the line, where it is and its shaped text.
#[derive(Clone, Debug)]
pub(crate) struct ShownRow {
    pub line: usize,
    pub wrap: usize,
    /// The row's top.
    pub y: f32,
    /// Where the row's text starts (after the wrap indent, less the horizontal scroll).
    pub x: f32,
    /// The row's chars in its line.
    pub chars: Range<usize>,
    pub text: ShapedText,
    /// The first and last columns drawn within the text margins (the last before the first
    /// when nothing is).
    pub visible: [usize; 2],
}

/// What the view keeps between frames.
#[derive(Default)]
pub(crate) struct ViewState {
    /// The rows that show, from the last layout.
    pub rows: Vec<ShownRow>,
    /// The widest line, from the last layout.
    pub max_width: f32,
    /// The text's width and height (Godot's `content_size_cache`), from the last layout.
    pub content: [f32; 2],
    /// The minimum size the layout last got.
    pub min: [f32; 2],
    /// A smooth scroll moving toward `target` rows.
    pub scrolling: bool,
    pub target: f64,
    /// The smooth scroll came from a minimap click.
    pub minimap_clicked: bool,
    /// A press on the minimap is held, and whether it drags the view (from `minimap_ratio` of
    /// the bar at `minimap_click_y`).
    pub dragging_minimap: bool,
    pub can_drag_minimap: bool,
    pub minimap_ratio: f64,
    pub minimap_click_y: f32,
    /// The pointer is over the minimap's lines that show in the view.
    pub hovering_minimap: bool,
}

/// The view's geometry, read from the node, its theme and its parts.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Frame {
    pub size: [f32; 2],
    /// The current style box's margins (left, top, right, bottom) and minimum size.
    pub margins: [f32; 4],
    pub style_min: [f32; 2],
    /// Godot's `get_line_height`: the font's height plus `line_spacing`.
    pub line_height: f32,
    /// The drawn gutters' widths plus their padding.
    pub gutters: f32,
    /// The minimap's width while it is drawn.
    pub minimap: f32,
    pub rtl: bool,
    /// Lines wrap into rows.
    pub wrapping: bool,
    /// The bars' room while they show.
    pub h_bar: f32,
    pub v_bar: f32,
    pub v_scroll: f64,
    pub h_scroll: f64,
    /// The vertical bar's range end.
    pub v_max: f64,
    pub wrap_offset: f32,
}

impl Frame {
    /// Godot's `_get_control_height` (whole units).
    pub fn control_height(&self) -> f32 {
        (self.size[1] - self.style_min[1] - self.h_bar).trunc()
    }

    /// Godot's `get_visible_line_count`: whole rows that fit.
    pub fn visible_rows(&self) -> usize {
        (self.control_height() / self.line_height).max(0.0) as usize
    }

    /// Where text starts: the left margin (rounded up) and the gutters.
    pub fn text_x(&self) -> f32 {
        self.margins[0].ceil() + self.gutters
    }

    /// Where text ends: the right margin (rounded down) and the minimap.
    pub fn text_end(&self) -> f32 {
        self.size[0] - self.margins[2].floor() - self.minimap
    }

    /// Godot's `wrap_at_column`.
    pub fn wrap_width(&self) -> f32 {
        self.size[0]
            - self.style_min[0]
            - self.gutters
            - self.minimap
            - self.v_bar
            - self.wrap_offset
    }

    /// The fraction of a row the view is scrolled past its first row.
    pub fn v_fraction(&self) -> f64 {
        (self.v_scroll - self.v_scroll.floor()).clamp(0.0, 1.0)
    }

    /// The row at the top.
    fn first_row(&self) -> usize {
        self.v_scroll.floor().max(0.0) as usize
    }

    /// Godot's `_get_visible_lines_offset`: the part of a row the last visible row lacks.
    fn visible_lines_offset(&self) -> f64 {
        let total = (self.control_height() / self.line_height) as f64;
        1.0 - (total - total.floor()).clamp(0.001, 1.0)
    }

    /// The minimap's left edge.
    fn minimap_x(&self) -> f32 {
        self.size[0] - self.margins[2].floor()
    }
}

fn shown(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiCanvas>(e).is_some_and(|c| c.visible)
}

/// The part of `e` named `name`.
pub(crate) fn part(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    let sym = registry.symbol(name)?.0;
    tree::children(registry, e).into_iter().find(|&k| {
        registry
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(e) && p.part == sym)
    })
}

/// The horizontal and vertical scroll bars of text edit `e`, when it has them.
pub(crate) fn bars(registry: &Registry, e: Entity) -> Option<[Entity; 2]> {
    Some([
        part(registry, e, TEXT_EDIT_H_SCROLL_PART)?,
        part(registry, e, TEXT_EDIT_V_SCROLL_PART)?,
    ])
}

/// The current style box of `e`: `normal`, or `read_only` while not editable.
pub(crate) fn style_box(registry: &Registry, e: Entity) -> Option<StyleBox> {
    let editable = registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable);
    let name = if editable { "normal" } else { "read_only" };
    let b = value(registry, e, DATA_STYLEBOX, name).entity()?;
    StyleBox::get(registry, b)
}

/// The geometry of text edit `e`; `None` if it is none.
pub(crate) fn frame(registry: &Registry, e: Entity) -> Option<Frame> {
    let ta = registry.get::<UiTextArea>(e)?;
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let sb = style_box(registry, e);
    let margins = std::array::from_fn(|s| sb.map_or(0.0, |b| b.margin(s)));
    let style_min = sb.map_or([0.0; 2], |b| b.min_size());
    let int = |name| value(registry, e, DATA_CONSTANT, name).int() as f32;
    let line_spacing = int("line_spacing");
    let font_h = text::string_size(registry, e, "")
        .map_or(0.0, |s| s[1])
        .trunc();
    let room = |b: Option<Entity>, axis: usize| {
        b.filter(|&b| shown(registry, b)).map_or(0.0, |b| {
            layout::arrangers::kid(registry, b).bound_min()[axis]
        })
    };
    let bars = bars(registry, e);
    let range_of = |b: Option<Entity>| {
        b.and_then(|b| registry.get::<UiRange>(b))
            .copied()
            .unwrap_or(UiRange {
                max: 0.0,
                ..UiRange::default()
            })
    };
    Some(Frame {
        size,
        margins,
        style_min,
        line_height: (font_h + line_spacing).max(1.0),
        gutters: super::gutters::total_width(registry, e),
        minimap: if ta.minimap_draw {
            ta.minimap_width as f32
        } else {
            0.0
        },
        rtl: registry
            .get::<UiGlobal>(e)
            .is_some_and(|g| g.flags & GLOBAL_RTL != 0),
        wrapping: ta.wrap_mode != WRAP_NONE,
        h_bar: room(bars.map(|b| b[0]), 1),
        v_bar: room(bars.map(|b| b[1]), 0),
        v_scroll: range_of(bars.map(|b| b[1])).value,
        h_scroll: range_of(bars.map(|b| b[0])).value,
        v_max: range_of(bars.map(|b| b[1])).max,
        wrap_offset: int("wrap_offset"),
    })
}

/// How text edit `e` wraps its lines; `None` while it does not.
pub(crate) fn wrap(registry: &Registry, e: Entity) -> Option<Wrap> {
    let ta = registry.get::<UiTextArea>(e)?;
    if ta.wrap_mode == WRAP_NONE {
        return None;
    }
    let f = frame(registry, e)?;
    let flags = match ta.autowrap_mode {
        text::AUTOWRAP_WORD_SMART => {
            BreakFlags::WORD_BOUND | BreakFlags::ADAPTIVE | BreakFlags::MANDATORY
        }
        text::AUTOWRAP_WORD => BreakFlags::WORD_BOUND | BreakFlags::MANDATORY,
        text::AUTOWRAP_ARBITRARY => BreakFlags::GRAPHEME_BOUND | BreakFlags::MANDATORY,
        _ => BreakFlags::MANDATORY,
    };
    Some(Wrap {
        width: f.wrap_width().trunc(),
        flags,
        indent: ta.indent_wrapped_lines,
    })
}

/// Runs `f` on text edit `e`'s model, measured as its view wraps (one unit per char without
/// the text cache), and its view state.
fn model<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut MultilineEdit, &mut ViewState) -> R,
) -> Option<R> {
    with_area(registry, e, |m, b, s| match m {
        Some(m) => f(&mut b.edit(m), &mut s.view),
        None => f(
            &mut b.edit(&mut ColumnMetrics as &mut dyn LineMetrics),
            &mut s.view,
        ),
    })
}

// Rows.

/// The rows line `l` takes: at least one, none while it is hidden.
pub(crate) fn rows_of(t: &mut MultilineEdit, l: usize) -> usize {
    if t.is_line_hidden(l) {
        0
    } else {
        t.line_wrap_count(l) + 1
    }
}

/// Godot's `get_total_visible_line_count`: every row of every line.
pub(crate) fn total_rows(t: &mut MultilineEdit) -> usize {
    (0..t.line_count()).map(|l| rows_of(t, l)).sum()
}

/// The index among all rows of row `wrap` of line `line`.
pub(crate) fn row_index(t: &mut MultilineEdit, line: usize, wrap: usize) -> usize {
    (0..line.min(t.line_count()))
        .map(|l| rows_of(t, l))
        .sum::<usize>()
        + wrap
}

/// The line and row of the row `row` rows from the top (Godot's `_scroll_moved`): past the
/// end, the last row shown.
pub(crate) fn row_line(t: &mut MultilineEdit, row: usize) -> (usize, usize) {
    let mut seen = 0;
    for l in 0..t.line_count() {
        let n = rows_of(t, l);
        if seen + n > row {
            return (l, row - seen);
        }
        seen += n;
    }
    let last = t.last_unhidden_line();
    (last, rows_of(t, last) - 1)
}

/// Godot's `get_visible_line_count_in_range`: the rows of lines `a` to `b` (either order).
fn rows_in(t: &mut MultilineEdit, a: usize, b: usize) -> usize {
    (a.min(b)..=a.max(b)).map(|l| rows_of(t, l)).sum()
}

/// Godot's `get_next_visible_line_index_offset_from`: how many lines from row `wrap` of line
/// `line` it takes to cover `amount` rows (back while negative; hidden lines take none), and
/// the row of the line reached.
pub(crate) fn next_offset(
    t: &mut MultilineEdit,
    line: usize,
    wrap: usize,
    amount: i64,
    wrapping: bool,
) -> (usize, usize) {
    let n = t.line_count();
    if line >= n || !(wrapping || t.is_line_folding_enabled()) {
        return (amount.unsigned_abs() as usize, 0);
    }
    let wraps = |t: &mut MultilineEdit, l: usize| t.line_wrap_count(l) as i64;
    let (total, w) = if amount == 0 {
        (0, 0)
    } else if amount > 0 {
        let (mut seen, mut total, mut i) = (-(wrap as i64), 0, line);
        while i < n {
            total += 1;
            seen += rows_of(t, i) as i64;
            if seen >= amount {
                break;
            }
            i += 1;
        }
        let w = wraps(t, i.min(n - 1)) - (seen - amount).max(0);
        // Ending on a hidden line, the last line shown before it is the one reached.
        let last = line + total - 1;
        if t.is_line_hidden(last) {
            let (back, w) = next_offset(t, last, 0, -1, wrapping);
            (total - (back - 1), w as i64)
        } else {
            (total, w)
        }
    } else {
        let amount = -amount;
        let (mut seen, mut total) = (-(wraps(t, line) - wrap as i64), 0);
        for i in (0..=line).rev() {
            total += 1;
            seen += rows_of(t, i) as i64;
            if seen >= amount {
                break;
            }
        }
        (total, (seen - amount).max(0))
    };
    (total, w.max(0) as usize)
}

/// Godot's `get_scroll_pos_for_line`: the scroll position showing row `wrap` of `line` first;
/// 0 for a row that is not there.
fn scroll_pos(t: &mut MultilineEdit, line: usize, wrap: usize) -> f64 {
    if line >= t.line_count() || wrap > t.line_wrap_count(line) {
        return 0.0;
    }
    row_index(t, line, wrap) as f64
}

fn first_visible(t: &mut MultilineEdit, f: &Frame) -> (usize, usize) {
    row_line(t, f.first_row())
}

fn last_full_visible(t: &mut MultilineEdit, f: &Frame) -> (usize, usize) {
    let (line, wrap) = first_visible(t, f);
    let (n, w) = next_offset(t, line, wrap, f.visible_rows() as i64, f.wrapping);
    ((line + n).saturating_sub(1).min(t.line_count() - 1), w)
}

// Scrolling.

/// The vertical scroll position of text edit `e`, in rows (Godot's `get_v_scroll`).
pub fn text_edit_v_scroll(registry: &Registry, e: Entity) -> f64 {
    frame(registry, e).map_or(0.0, |f| f.v_scroll)
}

/// The horizontal scroll position of text edit `e`, in units (Godot's `get_h_scroll`).
pub fn text_edit_h_scroll(registry: &Registry, e: Entity) -> f64 {
    frame(registry, e).map_or(0.0, |f| f.h_scroll.trunc())
}

fn set_v(registry: &mut Registry, e: Entity, rows: f64, cause: u32) {
    if let Some([_, v]) = bars(registry, e) {
        let _ = range::set(registry, v, rows, Some(cause));
    }
}

fn set_h(registry: &mut Registry, e: Entity, x: f64, cause: u32) {
    if let Some([h, _]) = bars(registry, e) {
        let _ = range::set(registry, h, x.max(0.0), Some(cause));
    }
}

/// Scrolls text edit `e` to `rows` (Godot's `set_v_scroll`), clamped to its bar.
pub fn set_text_edit_v_scroll(registry: &mut Registry, e: Entity, rows: f64) {
    set_v(registry, e, rows, CAUSE_API);
}

/// Scrolls text edit `e` sideways to `x` (Godot's `set_h_scroll`), clamped to its bar.
pub fn set_text_edit_h_scroll(registry: &mut Registry, e: Entity, x: f64) {
    set_h(registry, e, x, CAUSE_API);
}

/// Sets how many rows a second text edit `e` scrolls smoothly (Godot's `set_v_scroll_speed`);
/// a speed under 1 is refused.
pub fn set_text_edit_v_scroll_speed(
    registry: &mut Registry,
    e: Entity,
    speed: f32,
) -> Result<(), String> {
    if speed < 1.0 {
        return Err(format!(
            "a scroll speed is at least 1 row a second, not {speed}"
        ));
    }
    let ta = registry
        .get_mut::<UiTextArea>(e)
        .ok_or("the node is no text edit")?;
    ta.v_scroll_speed = speed;
    Ok(())
}

/// The scroll position that shows row `wrap` of `line` of text edit `e` first (Godot's
/// `get_scroll_pos_for_line`); 0 for a row that is not there.
pub fn text_edit_scroll_pos_for_line(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    wrap: usize,
) -> f64 {
    model(registry, e, |t, _| scroll_pos(t, line, wrap)).unwrap_or(0.0)
}

/// Stops a smooth scroll (and a minimap click's) of text edit `e`.
fn stop_scrolling(s: &mut ViewState) {
    s.scrolling = false;
    s.minimap_clicked = false;
}

/// Shows row `wrap` of `line` first in text edit `e` (Godot's `set_line_as_first_visible`);
/// a row that is not there changes nothing.
pub fn set_text_edit_line_as_first_visible(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    wrap: usize,
) {
    let to = model(registry, e, |t, s| {
        let valid = line < t.line_count() && wrap <= t.line_wrap_count(line);
        valid.then(|| {
            stop_scrolling(s);
            scroll_pos(t, line, wrap)
        })
    });
    if let Some(Some(v)) = to {
        set_v(registry, e, v, CAUSE_API);
    }
}

/// Shows row `wrap` of `line` in the middle of text edit `e` (Godot's
/// `set_line_as_center_visible`).
pub fn set_text_edit_line_as_center_visible(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    wrap: usize,
) {
    let Some(f) = frame(registry, e) else {
        return;
    };
    let to = model(registry, e, |t, s| {
        if line >= t.line_count() || wrap > t.line_wrap_count(line) {
            return None;
        }
        stop_scrolling(s);
        let back = -(f.visible_rows() as i64) / 2 - 1;
        let (n, w) = next_offset(t, line, wrap, back, f.wrapping);
        let first = line as i64 - n as i64 + 1;
        Some(if first < 0 {
            0.0
        } else {
            scroll_pos(t, first as usize, w)
        })
    });
    if let Some(Some(v)) = to {
        set_v(registry, e, v, CAUSE_API);
    }
}

/// Shows row `wrap` of `line` last in text edit `e` (Godot's `set_line_as_last_visible`; the
/// row below it shows in part).
pub fn set_text_edit_line_as_last_visible(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    wrap: usize,
) {
    let Some(f) = frame(registry, e) else {
        return;
    };
    let to = model(registry, e, |t, s| {
        if line >= t.line_count() || wrap > t.line_wrap_count(line) {
            return None;
        }
        stop_scrolling(s);
        let visible = f.visible_rows() as i64;
        let (n, w) = next_offset(t, line, wrap, -visible - 1, f.wrapping);
        let first = (line as i64 - n as i64 + 1).max(0) as usize;
        Some(if (rows_in(t, 0, line) as i64) < visible + 1 {
            0.0
        } else {
            scroll_pos(t, first, w) + f.visible_lines_offset()
        })
    });
    if let Some(Some(v)) = to {
        set_v(registry, e, v, CAUSE_API);
    }
}

/// The first line that shows and the row of it at the top (Godot's `get_first_visible_line`
/// and `first_visible_line_wrap_ofs`).
pub fn text_edit_first_visible_line(registry: &mut Registry, e: Entity) -> (usize, usize) {
    let Some(f) = frame(registry, e) else {
        return (0, 0);
    };
    model(registry, e, |t, _| first_visible(t, &f)).unwrap_or((0, 0))
}

/// The last line that shows whole and its row (Godot's `get_last_full_visible_line` and
/// `get_last_full_visible_line_wrap_index`).
pub fn text_edit_last_full_visible_line(registry: &mut Registry, e: Entity) -> (usize, usize) {
    let Some(f) = frame(registry, e) else {
        return (0, 0);
    };
    model(registry, e, |t, _| last_full_visible(t, &f)).unwrap_or((0, 0))
}

/// Godot's `get_visible_line_count`: the rows that fit in text edit `e`.
pub fn text_edit_visible_line_count(registry: &Registry, e: Entity) -> usize {
    frame(registry, e).map_or(0, |f| f.visible_rows())
}

/// Godot's `get_visible_line_count_in_range`: the rows of lines `a` to `b` of text edit `e`;
/// 0 when either is not there.
pub fn text_edit_visible_line_count_in_range(
    registry: &mut Registry,
    e: Entity,
    a: usize,
    b: usize,
) -> usize {
    model(registry, e, |t, _| {
        let n = t.line_count();
        if a < n && b < n { rows_in(t, a, b) } else { 0 }
    })
    .unwrap_or(0)
}

/// Godot's `get_next_visible_line_offset_from`: how many lines from `line` of text edit `e` it
/// takes to pass `amount` lines that are not hidden (back while negative).
pub fn text_edit_next_visible_line_offset_from(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    amount: i64,
) -> usize {
    model(registry, e, |t, _| {
        t.next_visible_line_offset_from(line, amount)
    })
    .unwrap_or(amount.unsigned_abs() as usize)
}

/// Godot's `get_next_visible_line_index_offset_from`: the lines from row `wrap` of `line` of
/// text edit `e` that cover `amount` rows (back while negative) and the row reached.
pub fn text_edit_next_visible_line_index_offset_from(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    wrap: usize,
    amount: i64,
) -> (usize, usize) {
    let wrapping = frame(registry, e).is_some_and(|f| f.wrapping);
    model(registry, e, |t, _| {
        next_offset(t, line, wrap, amount, wrapping)
    })
    .unwrap_or((0, 0))
}

/// Godot's `is_line_in_viewport`: whether `line` of text edit `e` shows whole.
pub fn text_edit_is_line_in_viewport(registry: &mut Registry, e: Entity, line: usize) -> bool {
    let Some(f) = frame(registry, e) else {
        return false;
    };
    model(registry, e, |t, _| {
        if line >= t.line_count() {
            return false;
        }
        let ((fl, fw), (ll, _)) = (first_visible(t, &f), last_full_visible(t, &f));
        // Godot's quirk: the line is compared with the first row's index.
        !(line < fl || (line == fl && line < fw) || line > ll)
    })
    .unwrap_or(false)
}

/// Godot's `get_total_visible_line_count`: the rows of every line of text edit `e`.
pub fn text_edit_total_rows(registry: &mut Registry, e: Entity) -> usize {
    model(registry, e, |t, _| total_rows(t)).unwrap_or(0)
}

/// Godot's `get_line_height`.
pub fn text_edit_line_height(registry: &Registry, e: Entity) -> f32 {
    frame(registry, e).map_or(1.0, |f| f.line_height)
}

// Following the caret.

/// Godot's `adjust_viewport_to_caret`: scrolls text edit `e` the least that shows caret
/// `caret` (vertically, and sideways while lines do not wrap).
pub fn text_edit_adjust_viewport_to_caret(registry: &mut Registry, e: Entity, caret: usize) {
    let Some(f) = frame(registry, e) else {
        return;
    };
    let to = model(registry, e, |t, _| {
        if caret >= t.caret_count() {
            return None;
        }
        let at = (t.caret_line(caret), t.caret_wrap_index(caret));
        if at < first_visible(t, &f) {
            Some((true, at))
        } else if at > last_full_visible(t, &f) {
            Some((false, at))
        } else {
            None
        }
    });
    let Some(to) = to else {
        return;
    };
    match to {
        Some((true, (l, w))) => set_text_edit_line_as_first_visible(registry, e, l, w),
        Some((false, (l, w))) => set_text_edit_line_as_last_visible(registry, e, l, w),
        None => {}
    }
    adjust_horizontally(registry, e, caret, false);
}

/// The key and pointer handlers' name for [`text_edit_adjust_viewport_to_caret`].
pub(crate) fn adjust_viewport_to_caret(registry: &mut Registry, e: Entity, caret: usize) {
    text_edit_adjust_viewport_to_caret(registry, e, caret);
}

/// Godot's `center_viewport_to_caret`: shows caret `caret` of text edit `e` in the middle,
/// and sideways its selection when it is on one line.
pub fn text_edit_center_viewport_to_caret(registry: &mut Registry, e: Entity, caret: usize) {
    let at = model(registry, e, |t, s| {
        stop_scrolling(s);
        (caret < t.caret_count()).then(|| (t.caret_line(caret), t.caret_wrap_index(caret)))
    });
    if let Some(Some((l, w))) = at {
        set_text_edit_line_as_center_visible(registry, e, l, w);
        adjust_horizontally(registry, e, caret, true);
    }
}

/// Godot's `_adjust_viewport_to_caret_horizontally`: scrolls sideways the least that shows the
/// caret (or its one-line selection with `maximize`), with 20 units to spare; wrapped text
/// does not scroll sideways.
fn adjust_horizontally(registry: &mut Registry, e: Entity, caret: usize, maximize: bool) {
    let Some(f) = frame(registry, e) else {
        return;
    };
    if f.wrapping {
        set_h(registry, e, 0.0, CAUSE_API);
        return;
    }
    let width = (f.size[0] - f.style_min[0]).trunc() - f.gutters - f.minimap - f.v_bar - 20.0;
    if width <= 0.0 {
        return;
    }
    let span = with_area(registry, e, |m, b, _| {
        if caret >= b.caret_count() {
            return None;
        }
        let l = b.caret_line(caret);
        let line = b.line(l).to_string();
        let mut m = m;
        let mut x = |c: usize| {
            let x = match m.as_mut() {
                Some(m) => m.caret_x(&line, c),
                None => c as f32,
            };
            x.trunc()
        };
        let (from, to) = (b.selection_from(caret), b.selection_to(caret));
        Some(
            if maximize && b.has_selection(Some(caret)) && from.0 == to.0 {
                let after = b.is_caret_after_selection_origin(caret);
                (x(from.1), x(to.1), after)
            } else {
                let c = x(b.caret_column(caret));
                (c, c, true)
            },
        )
    });
    let Some(Some((mut start, mut end, mut prefer_end))) = span else {
        return;
    };
    if start > end {
        // Right-to-left text.
        std::mem::swap(&mut start, &mut end);
        prefer_end = !prefer_end;
    }
    let mut first = f.h_scroll.trunc() as f32;
    if !prefer_end && end > first + width {
        first = end - width + 1.0;
    }
    if start < first {
        first = start;
    }
    if prefer_end && end > first + width {
        first = end - width + 1.0;
    }
    set_h(registry, e, first as f64, CAUSE_API);
}

/// Whether caret `caret` of text edit `e` showed at the last layout (Godot's
/// `is_caret_visible`).
pub fn text_edit_is_caret_visible(registry: &Registry, e: Entity, caret: usize) -> bool {
    let Some(f) = frame(registry, e) else {
        return false;
    };
    let Some(areas) = super::AREAS.read(registry) else {
        return false;
    };
    let Some(a) = areas.areas.get(&e) else {
        return false;
    };
    let b = &a.buffer;
    if caret >= b.caret_count() {
        return false;
    }
    let (line, column) = (b.caret_line(caret), b.caret_column(caret));
    let Some(r) = row_with(&a.state.view.rows, line, column) else {
        return false;
    };
    let x = r.x + caret_x(&r.text, column);
    r.y + f.line_height >= f.margins[1] && x >= f.text_x() && x <= f.text_end()
}

// Smooth scrolling, the wheel and the scroll keys.

fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// Godot's `_scroll_up` / `_scroll_down` by `delta` rows (down while positive): at once, or
/// smoothly from tick to tick with `animate` while `scroll_smooth`.
fn scroll_by(registry: &mut Registry, e: Entity, delta: f64, animate: bool, cause: u32) {
    let Some(&ta) = registry.get::<UiTextArea>(e) else {
        return;
    };
    let Some([_, vb]) = bars(registry, e) else {
        return;
    };
    let r = registry.get::<UiRange>(vb).copied().unwrap_or_default();
    let smooth = ta.scroll_smooth;
    let set_now = with_area(registry, e, |_, _, s| {
        let s = &mut s.view;
        if s.scrolling && smooth && sign(s.target - r.value) != sign(delta) {
            stop_scrolling(s);
        }
        let from = if s.scrolling { s.target } else { r.value };
        s.target = from + delta;
        if !smooth {
            return true;
        }
        if delta < 0.0 {
            s.target = s.target.max(0.0);
        } else {
            s.target = s.target.min((r.max - r.page).round());
        }
        if !animate || (s.target - r.value).abs() < 1.0 {
            true
        } else {
            s.scrolling = true;
            false
        }
    });
    let target = super::state(registry, e, |s| s.view.target).unwrap_or(r.value);
    if set_now == Some(true) {
        set_v(registry, e, target, cause);
    }
}

fn delta(registry: &Registry) -> f64 {
    let core = registry.find_singleton(luna_ecs::CORE);
    core.and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.delta)
}

/// Per frame before layout: a smooth scroll moves `v_scroll_speed` rows a second toward its
/// target (3000 after a minimap click).
pub(crate) fn tick(registry: &mut Registry, e: Entity) {
    let Some((true, target, fast)) = super::state(registry, e, |s| {
        (s.view.scrolling, s.view.target, s.view.minimap_clicked)
    }) else {
        return;
    };
    let speed = registry
        .get::<UiTextArea>(e)
        .map_or(1.0, |t| t.v_scroll_speed) as f64;
    let v = text_edit_v_scroll(registry, e);
    let dist = (target - v).abs();
    let vel = sign(target - v) * if fast { MINIMAP_SPEED } else { speed } * delta(registry);
    let done = dist == 0.0 || vel.abs() >= dist;
    set_v(registry, e, if done { target } else { v + vel }, CAUSE_API);
    if done {
        with_area(registry, e, |_, _, s| stop_scrolling(&mut s.view));
    }
}

fn modifiers(registry: &Registry) -> u32 {
    // shortcut: the modifiers at the end of the frame's input, as the view panner reads them.
    registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<KeyboardState>(p))
        .map_or(0, |k| k.modifiers)
}

/// The wheel or a pan gesture over text edit `e` (Godot's `gui_input` scrolling): the wheel
/// scrolls 3 rows a notch while the vertical bar shows, 15 with Alt, 100 units sideways with
/// Shift or turned sideways; nothing with the command key. Returns whether it scrolled.
pub(crate) fn wheel(registry: &mut Registry, e: Entity, r: &InputEvent) -> bool {
    if r.kind != INPUT_WHEEL && r.kind != INPUT_PAN {
        return false;
    }
    let Some(f) = frame(registry, e) else {
        return false;
    };
    let Some([hb, vb]) = bars(registry, e) else {
        return false;
    };
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        CAUSE_POINTER
    };
    let h = |registry: &Registry| registry.get::<UiRange>(hb).map_or(0.0, |r| r.value);
    let before = [f.v_scroll, h(registry)];
    let (dx, dy) = (r.dx as f64, r.dy as f64);
    if r.kind == INPUT_PAN {
        scroll_by(registry, e, dy, false, cause);
        set_h(registry, e, h(registry) + dx * 100.0, cause);
    } else {
        let mods = modifiers(registry);
        let command = if luna_platform::command_is_meta() {
            MOD_META
        } else {
            MOD_CTRL
        };
        // A wheel turned up (dy > 0) scrolls back.
        if dy != 0.0 && mods & command == 0 {
            if mods & MOD_SHIFT != 0 {
                set_h(registry, e, h(registry) - dy * 100.0, cause);
            } else if mods & MOD_ALT != 0 {
                scroll_by(registry, e, -dy * 15.0, true, cause);
            } else if shown(registry, vb) {
                scroll_by(registry, e, -dy * 3.0, true, cause);
            }
        }
        if dx != 0.0 {
            set_h(registry, e, h(registry) + dx * 100.0, cause);
        }
    }
    [text_edit_v_scroll(registry, e), h(registry)] != before
}

/// The scrolling key actions on text edit `e` (`ui_text_scroll_up` / `_down`,
/// `ui_text_caret_page_up` / `_down`; `shift` extends the selection); returns whether `name`
/// is one of them.
pub(crate) fn scroll_action(
    registry: &mut Registry,
    e: Entity,
    name: &str,
    shift: bool,
    cause: u32,
) -> bool {
    match name {
        "ui_text_scroll_up" => scroll_lines(registry, e, false, cause),
        "ui_text_scroll_down" => scroll_lines(registry, e, true, cause),
        "ui_text_caret_page_up" => page(registry, e, false, shift, cause),
        "ui_text_caret_page_down" => page(registry, e, true, shift, cause),
        _ => return false,
    }
    true
}

/// Godot's `_scroll_lines_up` / `_down`: one row, carets without a selection kept in view.
fn scroll_lines(registry: &mut Registry, e: Entity, down: bool, cause: u32) {
    let Some(f) = frame(registry, e) else {
        return;
    };
    set_v(
        registry,
        e,
        f.v_scroll + if down { 1.0 } else { -1.0 },
        cause,
    );
    let Some(f) = frame(registry, e) else {
        return;
    };
    edit_caused(registry, e, cause, |t, s: &mut AreaState| {
        stop_scrolling(&mut s.view);
        let (first, last) = (first_visible(t, &f), last_full_visible(t, &f));
        for i in 0..t.caret_count() {
            if t.has_selection(Some(i)) {
                continue;
            }
            let at = (t.caret_line(i), t.caret_wrap_index(i));
            let to = if down && at < first {
                first
            } else if !down && at > last {
                last
            } else {
                continue;
            };
            t.set_caret_line(to.0 as i64, to.1 as i64, i);
        }
        t.merge_overlapping_carets();
    });
}

/// Godot's `_move_caret_page_up` / `_down`: every caret a page of rows, the view following the
/// main caret.
fn page(registry: &mut Registry, e: Entity, down: bool, shift: bool, cause: u32) {
    let Some(f) = frame(registry, e) else {
        return;
    };
    let rows = f.visible_rows() as i64;
    edit_caused(registry, e, cause, |t, _| {
        t.push_current_op();
        for i in 0..t.caret_count() {
            if shift {
                t.pre_shift_selection(i);
            } else {
                t.deselect(Some(i));
            }
            let (l, w) = (t.caret_line(i), t.caret_wrap_index(i));
            let amount = if down { rows } else { -rows };
            let (n, nw) = next_offset(t, l, w, amount, f.wrapping);
            let to = if down {
                l as i64 + n as i64 - 1
            } else {
                l as i64 - n as i64 + 1
            };
            t.set_caret_line(to, nw as i64, i);
        }
        t.merge_overlapping_carets();
    });
    text_edit_adjust_viewport_to_caret(registry, e, 0);
}

// Positions.

/// The line and column under `pos` (node units) in text edit `e` (Godot's
/// `get_line_column_at_pos`): below the text the end of the line there with `clamp_line`, else
/// `None`; left or right of a row its nearest column with `clamp_column`, else `None`.
pub fn text_edit_line_column_at(
    registry: &mut Registry,
    e: Entity,
    pos: [f32; 2],
    clamp_line: bool,
    clamp_column: bool,
) -> Option<(usize, usize)> {
    let f = frame(registry, e)?;
    let mid = registry
        .get::<UiTextEdit>(e)
        .is_some_and(|t| t.caret_mid_grapheme);
    let x = if f.rtl { f.size[0] - pos[0] } else { pos[0] };
    with_area(registry, e, |m, b, _| {
        let m = m?;
        let mut t = b.edit(m);
        let rows = (pos[1] - f.margins[1]) / f.line_height + f.v_fraction() as f32;
        let (first, first_wrap) = first_visible(&mut t, &f);
        let (row, wrap) = if f.wrapping || t.is_line_folding_enabled() {
            let amount = (rows + sign(rows as f64) as f32) as i64;
            let (n, w) = next_offset(&mut t, first, first_wrap, amount, true);
            let n = n as i64 - 1;
            let row = if rows < 0.0 {
                first as i64 - n
            } else {
                first as i64 + n
            };
            (row, w)
        } else {
            (first as i64 + rows.floor() as i64, 0)
        };
        let row = row.clamp(0, t.line_count() as i64 - 1) as usize;
        if rows > rows_in(&mut t, first, row) as f32 {
            return clamp_line.then(|| (row, t.line_len(row)));
        }
        let shaped = m.shaped_rows(b.line(row));
        let (_, text, indent) = &shaped[wrap.min(shaped.len() - 1)];
        let mut colx = x - f.text_x() + f.h_scroll.trunc() as f32;
        colx = if f.rtl {
            text.width - colx + indent
        } else {
            colx - indent
        };
        if !clamp_column && (colx < 0.0 || colx > text.width) {
            return None;
        }
        let col = text.hit_test_position(colx)? as usize;
        let col = if mid {
            col
        } else {
            text.closest_character_pos(col as u32) as usize
        };
        Some((row, col))
    })
    .flatten()
}

/// The word under `pos` (node units) in text edit `e` (Godot's `get_word_at_pos`); empty when
/// there is none.
pub fn text_edit_word_at(registry: &mut Registry, e: Entity, pos: [f32; 2]) -> String {
    let Some((line, column)) = text_edit_line_column_at(registry, e, pos, false, false) else {
        return String::new();
    };
    with_area(registry, e, |_, b, _| {
        let word = (b.word_breaks(line).into_iter()).find(|w| w.start <= column && column <= w.end);
        word.map(|w| b.line(line).chars().skip(w.start).take(w.len()).collect())
    })
    .flatten()
    .unwrap_or_default()
}

/// The shown row holding (`line`, `column`); a row's end belongs to it when no row follows.
fn row_with(rows: &[ShownRow], line: usize, column: usize) -> Option<&ShownRow> {
    rows.iter().find(|r| {
        r.line == line
            && column >= r.chars.start
            && (column < r.chars.end
                || (column == r.chars.end
                    && !rows.iter().any(|n| n.line == line && n.wrap == r.wrap + 1)))
    })
}

/// Where the char at (`line`, `column`) of text edit `e` shows, as of the last layout
/// (Godot's `get_rect_at_line_column`): `[-1, -1, 0, 0]` when it does not show, all zeros for
/// empty text.
pub fn text_edit_rect_at(registry: &Registry, e: Entity, line: usize, column: usize) -> [f32; 4] {
    const NONE: [f32; 4] = [-1.0, -1.0, 0.0, 0.0];
    let Some(f) = frame(registry, e) else {
        return NONE;
    };
    let empty = (super::AREAS.read(registry)).is_some_and(|a| {
        (a.areas.get(&e)).is_some_and(|a| a.buffer.line_count() == 1 && a.buffer.line_len(0) == 0)
    });
    if empty {
        return [0.0; 4];
    }
    let found = super::state(registry, e, |s| {
        let r = row_with(&s.view.rows, line, column)?;
        if column < r.visible[0] || column > r.visible[1] {
            return None;
        }
        // Godot's grapheme bounds: the first grapheme touching the column (the one before it
        // past the row's start).
        let b = (r.text.grapheme_bounds(column as u32)).unwrap_or_else(|| {
            let x = caret_x(&r.text, column);
            x..x
        });
        // Whole units, as Godot's `Rect2i`.
        let x = r.x.trunc();
        Some([
            (x + b.start).trunc(),
            r.y.trunc(),
            (b.end - b.start).trunc(),
            f.line_height,
        ])
    });
    found.flatten().unwrap_or(NONE)
}

/// The caret x of `column` in shaped row `row`.
pub(crate) fn caret_x(row: &ShapedText, column: usize) -> f32 {
    let c = row.carets(column as u32);
    let caret = (c.leading.filter(|l| !l.rtl)).or(c.trailing).or(c.leading);
    caret.map_or(0.0, |c| c.x)
}

/// The bottom left of the char at (`line`, `column`) (Godot's `get_pos_at_line_column`);
/// `[-1, -1]` when it does not show.
pub fn text_edit_pos_at(registry: &Registry, e: Entity, line: usize, column: usize) -> [f32; 2] {
    let r = text_edit_rect_at(registry, e, line, column);
    if r[0] == -1.0 {
        return [-1.0, -1.0];
    }
    [r[0], r[1] + text_edit_line_height(registry, e)]
}

// The minimap.

/// Godot's `get_minimap_visible_lines`: the minimap rows that fit in text edit `e`.
pub fn text_edit_minimap_visible_lines(registry: &Registry, e: Entity) -> usize {
    frame(registry, e).map_or(0, |f| (f.control_height() / MINIMAP_ROW).max(0.0) as usize)
}

/// Godot's `get_minimap_line_at_pos`: the line of text edit `e`'s minimap at height `pos[1]`
/// (node units).
pub fn text_edit_minimap_line_at(registry: &mut Registry, e: Entity, pos: [f32; 2]) -> usize {
    let Some(f) = frame(registry, e) else {
        return 0;
    };
    let smooth = registry
        .get::<UiTextArea>(e)
        .is_some_and(|t| t.scroll_smooth);
    model(registry, e, |t, _| minimap_line(t, &f, smooth, pos[1])).unwrap_or(0)
}

fn minimap_line(t: &mut MultilineEdit, f: &Frame, smooth: bool, y: f32) -> usize {
    let rows = (y - f.margins[1]) / MINIMAP_ROW + f.v_fraction() as f32;
    let row_h = MINIMAP_ROW as i64;
    let minimap_rows = (f.control_height() / MINIMAP_ROW) as i64;
    let (first, first_wrap) = first_visible(t, f);
    // Godot counts from the line above the first that shows.
    let above = first as i64 - 1;
    let draw = f.visible_rows() as i64 + 2 + t.line_wrap_count(first) as i64;
    let height = f.control_height() as i64 - (draw - 1) * row_h;
    let small = f.v_max <= minimap_rows as f64;
    let span = if small {
        (minimap_rows - draw) as f64
    } else {
        f.v_max - draw as f64
    };
    let offset_y = if span == 0.0 {
        0
    } else {
        ((scroll_pos(t, first, 0) * height as f64).round() / span) as i64
    };
    let before = offset_y / row_h;
    let mut line = if small { -1 } else { above };
    if above > 0 && line >= 0 {
        line -= next_offset(t, above as usize, 0, -before, f.wrapping).0 as i64;
        line -= (line > 0 && smooth) as i64;
    }
    let line = line.max(0);
    let row = if f.wrapping {
        let amount = (rows + sign(rows as f64) as f32) as i64;
        let n = next_offset(t, line as usize, first_wrap, amount, true).0 as i64 - 1;
        if rows < 0.0 { line - n } else { line + n }
    } else {
        line + rows.floor() as i64
    };
    row.clamp(0, t.line_count() as i64 - 1) as usize
}

/// A left press at `p` (node units) on text edit `e`'s minimap (Godot's
/// `_update_minimap_click`): on the lines that show it starts dragging the view, elsewhere it
/// scrolls to centre the line pressed. Returns whether the minimap took it.
pub(crate) fn minimap_press(registry: &mut Registry, e: Entity, p: [f32; 2]) -> bool {
    let Some(&ta) = registry.get::<UiTextArea>(e) else {
        return false;
    };
    let Some(f) = frame(registry, e) else {
        return false;
    };
    if !ta.minimap_draw {
        return false;
    }
    let x = if f.rtl { f.size[0] - p[0] } else { p[0] };
    let end = f.minimap_x();
    let ratio = bars(registry, e)
        .and_then(|[_, v]| registry.get::<UiRange>(v))
        .map_or(0.0, |r| r.ratio());
    let delta = model(registry, e, |t, s| {
        if !s.dragging_minimap && (x < end - ta.minimap_width as f32 || x > end) {
            s.minimap_clicked = false;
            return None;
        }
        s.minimap_clicked = true;
        s.dragging_minimap = true;
        let row = minimap_line(t, &f, ta.scroll_smooth, p[1]);
        let (first, last) = (first_visible(t, &f).0, last_full_visible(t, &f).0);
        if row >= first && (row < last || row + 1 >= t.line_count()) {
            s.minimap_ratio = ratio;
            s.minimap_click_y = p[1];
            s.can_drag_minimap = true;
            return Some(None);
        }
        let back = -(f.visible_rows() as i64) / 2;
        let (n, w) = next_offset(t, row, 0, back, f.wrapping);
        let first_line = (row as i64 - n as i64 + 1).max(0) as usize;
        Some(Some(scroll_pos(t, first_line, w) - f.v_scroll))
    })
    .flatten();
    match delta {
        None => false,
        Some(d) => {
            if let Some(d) = d {
                scroll_by(registry, e, d, true, CAUSE_POINTER);
            }
            true
        }
    }
}

/// The pointer moved to `p` (left button held: `dragging`) over text edit `e` (Godot's
/// `_update_minimap_drag` and `_update_minimap_hover`); returns whether a minimap drag took it.
pub(crate) fn minimap_motion(
    registry: &mut Registry,
    e: Entity,
    p: [f32; 2],
    dragging: bool,
) -> bool {
    let Some(&ta) = registry.get::<UiTextArea>(e) else {
        return false;
    };
    let Some(f) = frame(registry, e) else {
        return false;
    };
    if !ta.minimap_draw {
        return false;
    }
    let x = if f.rtl { f.size[0] - p[0] } else { p[0] };
    let end = f.minimap_x();
    let over = x > end - ta.minimap_width as f32 && x < end;
    let Some((drag, ratio, click_y, held)) = model(registry, e, |t, s| {
        s.hovering_minimap = over && {
            let row = minimap_line(t, &f, ta.scroll_smooth, p[1]);
            row >= first_visible(t, &f).0 && row <= last_full_visible(t, &f).0
        };
        (
            s.can_drag_minimap,
            s.minimap_ratio,
            s.minimap_click_y,
            s.dragging_minimap,
        )
    }) else {
        return false;
    };
    if dragging && drag {
        let height = f
            .control_height()
            .min((f.v_max as f32 * MINIMAP_ROW).trunc());
        let diff = ((p[1] - click_y) / height) as f64;
        if let Some([_, v]) = bars(registry, e)
            && let Some(r) = registry.get::<UiRange>(v).copied()
        {
            set_v(registry, e, r.value_at_ratio(ratio + diff), CAUSE_POINTER);
        }
    }
    dragging && held
}

/// The left button went up over text edit `e`: a minimap drag ends.
pub(crate) fn minimap_release(registry: &mut Registry, e: Entity) {
    with_area(registry, e, |_, _, s| {
        s.view.dragging_minimap = false;
        s.view.can_drag_minimap = false;
    });
}

// Parts and layout.

fn spawn_part(registry: &mut Registry, e: Entity, kind: &str, name: &str) -> Entity {
    let p = spawn(registry, kind, Some(e)).expect("a text edit is a node");
    registry.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    let part = UiPart {
        owner: Some(e),
        part: registry.intern(name).0,
    };
    registry.insert(p, (part,));
    p
}

/// The text label and the scroll bars of text edit `e`, spawned when missing: the label
/// first (covering the node, clipping, ignoring the mouse), then the bars (hidden until the
/// text needs them).
pub(crate) fn parts(registry: &mut Registry, e: Entity) -> [Entity; 3] {
    let label = part(registry, e, TEXT_EDIT_TEXT_PART).unwrap_or_else(|| {
        let l = spawn_part(registry, e, "label", TEXT_EDIT_TEXT_PART);
        let first = tree::children(registry, e).into_iter().next();
        if first != Some(l) {
            registry
                .attach(l, e, first)
                .expect("the text part attaches");
        }
        registry.get_mut::<UiCanvas>(l).unwrap().clip_contents = true;
        registry.get_mut::<UiMouse>(l).unwrap().filter = MOUSE_IGNORE;
        let label = UiLabel {
            auto_translate: false,
            ..*registry.get::<UiLabel>(l).unwrap()
        };
        let place = UiPlace {
            anchors: [0.0, 0.0, 1.0, 1.0],
            ..*registry.get::<UiPlace>(l).unwrap()
        };
        registry.insert(l, (label, place));
        l
    });
    let mut bar = |name: &str, kind: &str| {
        part(registry, e, name).unwrap_or_else(|| {
            let b = spawn_part(registry, e, kind, name);
            registry.get_mut::<UiFocus>(b).unwrap().mode = FOCUS_NONE;
            registry.get_mut::<UiCanvas>(b).unwrap().visible = false;
            b
        })
    };
    let h = bar(TEXT_EDIT_H_SCROLL_PART, "hscroll_bar");
    let v = bar(TEXT_EDIT_V_SCROLL_PART, "vscroll_bar");
    [label, h, v]
}

/// The horizontal and vertical scroll bars of text edit `e` (Godot's `get_h_scroll_bar` and
/// `get_v_scroll_bar`), spawned when missing; `None` if `e` is no text edit.
pub fn text_edit_scroll_bars(registry: &mut Registry, e: Entity) -> Option<[Entity; 2]> {
    registry.get::<UiTextArea>(e)?;
    let [_, h, v] = parts(registry, e);
    Some([h, v])
}

fn put<T: luna_ecs::Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) -> bool {
    let differs = registry.get::<T>(e) != Some(&v);
    if differs {
        registry.insert(e, (v,));
    }
    differs
}

/// The measure function of text edits: the style box's minimum, plus the text's size along
/// the axes that fit their content (Godot's `get_minimum_size`).
pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<layout::MeasureFn> {
    registry.get::<UiTextArea>(e)?;
    Some(layout::MeasureFn {
        min: minimum,
        height_for_width: false,
    })
}

fn minimum(registry: &Registry, e: Entity, _: f32) -> [f32; 2] {
    let Some(ta) = registry.get::<UiTextArea>(e) else {
        return [0.0; 2];
    };
    let min = style_box(registry, e).map_or([0.0; 2], |b| b.min_size());
    let content = super::state(registry, e, |s| s.view.content).unwrap_or_default();
    let fit = [ta.fit_content_width, ta.fit_content_height];
    std::array::from_fn(|a| min[a] + if fit[a] { content[a] } else { 0.0 })
}

/// After layout: Godot's `_update_scrollbars` for every text edit (the bars' ranges, which
/// show, where they are), then the rows that show. Returns whether a bar showed, hid or moved,
/// or a size fitting the text changed.
pub(crate) fn after_layout(registry: &mut Registry) -> bool {
    let mut changed = false;
    for (e, ta) in all::<UiTextArea>(registry) {
        if registry.get::<UiNode>(e).is_none() {
            continue;
        }
        let [_, h, v] = parts(registry, e);
        changed |= update_bars(registry, e, &ta, h, v);
        // A bar that showed or hid changes the wrap width: settle in this frame.
        if changed {
            update_bars(registry, e, &ta, h, v);
        }
        keep_rows(registry, e);
    }
    changed
}

fn update_bars(registry: &mut Registry, e: Entity, ta: &UiTextArea, h: Entity, v: Entity) -> bool {
    let Some(f) = frame(registry, e) else {
        return false;
    };
    let Some((total, max_width)) = with_area(registry, e, |m, b, s| {
        let Some(m) = m else {
            return (b.line_count(), 0.0);
        };
        let lines: Vec<String> = (0..b.line_count()).map(|l| b.line(l).to_string()).collect();
        let width = (lines.iter())
            .map(|l| {
                m.shaped_rows(l)
                    .iter()
                    .map(|r| r.1.width)
                    .fold(0.0, f32::max)
            })
            .fold(0.0, f32::max);
        s.view.max_width = width;
        (total_rows(&mut b.edit(m)), width)
    }) else {
        return false;
    };
    let room = |b: Entity| layout::arrangers::kid(registry, b).bound_min();
    let (hmin, vmin) = (room(h), room(v));
    let visible = f.visible_rows() as i64;
    let mut rows = total as i64;
    if (ta.scroll_past_end_of_file && !ta.fit_content_height) || visible == 0 {
        rows += visible - 1;
    }
    let visible_width = (f.size[0] - f.style_min[0]).trunc();
    // Godot rounds shaped widths up.
    let total_width = max_width.ceil() + f.gutters + f.minimap;
    let content = [total_width + 10.0, rows.max(1) as f32 * f.line_height];
    let fits = [ta.fit_content_width, ta.fit_content_height];
    let min: [f32; 2] =
        std::array::from_fn(|a| f.style_min[a] + if fits[a] { content[a] } else { 0.0 });
    let mut changed = with_area(registry, e, |_, _, s| {
        s.view.content = content;
        std::mem::replace(&mut s.view.min, min) != min
    }) == Some(true);
    if changed {
        // A write the layout notices: it measures the node again.
        let _ = registry.get_mut::<UiTextEdit>(e);
    }
    // A text edit fitting its text shows a bar only when the text is larger than its maximum.
    let max = registry.get::<UiMeasure>(e).map_or([-1.0; 2], |m| m.max);
    let scrolls: [bool; 2] = std::array::from_fn(|a| {
        !fits[a] || (max[a] >= 0.0 && f.style_min[a] + content[a] > max[a])
    });
    let need_v = scrolls[1] && rows > visible;
    let exact = (f.control_height() / f.line_height) as f64;
    let page = visible as f64 + (exact - visible as f64).clamp(0.0, 1.0);
    let r = registry.get::<UiRange>(v).copied().unwrap_or_default();
    let (max, page) = if need_v {
        (rows as f64, page)
    } else {
        (0.0, 0.0)
    };
    put(
        registry,
        v,
        UiRange {
            min: 0.0,
            max,
            page,
            ..r
        },
    );
    let value = if need_v { r.value } else { 0.0 };
    let _ = range::set(registry, v, value, Some(CAUSE_API));
    let need_h = scrolls[0] && total_width > visible_width;
    let r = registry.get::<UiRange>(h).copied().unwrap_or_default();
    let (max, page) = if need_h {
        (total_width as f64, visible_width as f64)
    } else {
        (0.0, 0.0)
    };
    put(
        registry,
        h,
        UiRange {
            min: 0.0,
            max,
            page,
            ..r
        },
    );
    let value = if need_h { r.value } else { 0.0 };
    let _ = range::set(registry, h, value, Some(CAUSE_API));
    for (bar, need) in [(v, need_v), (h, need_h)] {
        let c = *registry.get::<UiCanvas>(bar).unwrap();
        changed |= put(registry, bar, UiCanvas { visible: need, ..c });
    }
    let [_, mt, _, mb] = f.margins;
    let [w, ht] = f.size;
    for (bar, offsets) in [
        // Godot's quirk: the vertical bar ends the top and bottom margins above the bottom.
        (v, [w - vmin[0], mt, w, ht - mt - mb]),
        (h, [0.0, ht - hmin[1], w - vmin[0], ht]),
    ] {
        let p = *registry.get::<UiPlace>(bar).unwrap();
        let place = UiPlace {
            anchors: [0.0; 4],
            offsets,
            ..p
        };
        changed |= put(registry, bar, place);
    }
    changed
}

/// The first and last columns of `text` drawn whole between `beg` and `end` when it starts at
/// `x` (Godot's draw loop); the last before the first when none is.
fn drawn_columns(
    text: &ShapedText,
    chars: &Range<usize>,
    x: f32,
    beg: f32,
    end: f32,
) -> [usize; 2] {
    let (mut first, mut last) = (chars.end, chars.start);
    let mut ofs = 0.0;
    for g in &text.glyphs {
        let mut drawn = false;
        for _ in 0..g.repeat {
            let inside = ofs + x >= beg && ofs + g.advance + x <= end;
            let real = g.font.is_some()
                || !(g.flags.contains(GlyphFlags::VIRTUAL)
                    || g.flags.contains(GlyphFlags::EMBEDDED_OBJECT));
            drawn |= inside && real;
            ofs += g.advance;
        }
        if drawn {
            first = first.min(g.cluster.start as usize);
            last = last.max(g.cluster.end as usize);
        }
        if ofs + x >= end {
            break;
        }
    }
    [first, last]
}

/// Keeps the rows that show from the scroll position (Godot's draw loop without drawing).
fn keep_rows(registry: &mut Registry, e: Entity) {
    let Some(f) = frame(registry, e) else {
        return;
    };
    with_area(registry, e, |m, b, s| {
        s.view.rows.clear();
        let Some(m) = m else {
            return;
        };
        let (line, wrap) = row_line(&mut b.edit(m), f.first_row());
        let rh = f.line_height;
        let top = f.margins[1] - wrap as f32 * rh - (f.v_fraction() as f32 * rh).round();
        let bottom = f.size[1] - f.margins[3];
        let (beg, end) = (f.text_x(), f.text_end());
        // Godot draws the rows that fit, two more and the first line's rows above the view.
        let mut left = f.visible_rows() + 2 + b.edit(m).line_wrap_count(line);
        let mut y = top;
        'lines: for l in line..b.line_count() {
            if b.is_line_hidden(l) {
                continue;
            }
            for (i, (chars, text, indent)) in m.shaped_rows(b.line(l)).into_iter().enumerate() {
                if y > bottom || left == 0 {
                    break 'lines;
                }
                left -= 1;
                let x = beg - f.h_scroll.trunc() as f32 + indent;
                let x = if f.rtl { f.size[0] - x - text.width } else { x };
                let visible = if y + rh < f.margins[1] {
                    // Above the view: nothing is drawn.
                    [chars.end, chars.start]
                } else {
                    drawn_columns(&text, &chars, x, beg, end)
                };
                s.view.rows.push(ShownRow {
                    line: l,
                    wrap: i,
                    y,
                    x,
                    visible,
                    chars,
                    text,
                });
                y += rh;
            }
        }
    });
}
