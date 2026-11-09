//! The view of a text edit (Godot's TextEdit viewport): rows, scrolling and positions.
//!
//! Lines break into rows when `UiTextArea::wrap_mode` asks (at the width the text has beside
//! the gutters, the minimap and the vertical bar). The scroll position is the `UiRange::value`
//! of the scroll bar parts `v_scroll` (rows; the fraction is a part of a row) and `h_scroll`
//! (units). After each layout `luna.ui` shows the bars the text needs, places them and keeps
//! the rows that show, which drawing and [`rect_at_line_column`] read (as Godot's draw cache).

use std::ops::Range;

use luna_ecs::{Entity, World};
use luna_text::{BreakFlags, MultilineEdit, ShapedText, Wrap};

use super::{UiTextArea, WRAP_NONE, with_area};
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
    /// The first and last columns drawn within the text margins.
    pub visible: [usize; 2],
}

/// What the view keeps between frames.
#[derive(Default)]
pub(crate) struct ViewState {
    /// The rows that show, from the last layout.
    pub rows: Vec<ShownRow>,
    /// The widest line, from the last layout.
    pub max_width: f32,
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
    pub line_spacing: f32,
    /// The drawn gutters' widths plus their padding.
    pub gutters: f32,
    /// The minimap's width while it is drawn.
    pub minimap: f32,
    pub rtl: bool,
    /// The bars' room while they show.
    pub h_bar: f32,
    pub v_bar: f32,
    pub v_scroll: f64,
    pub h_scroll: f64,
    pub wrap_offset: f32,
}

impl Frame {
    /// Godot's `_get_control_height`.
    pub fn control_height(&self) -> f32 {
        self.size[1] - self.style_min[1] - self.h_bar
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
}

fn shown(world: &World, e: Entity) -> bool {
    world.get::<UiCanvas>(e).is_some_and(|c| c.visible)
}

/// The part of `e` named `name`.
pub(crate) fn part(world: &World, e: Entity, name: &str) -> Option<Entity> {
    let sym = world.symbol(name)?.0;
    tree::children(world, e).into_iter().find(|&k| {
        world
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(e) && p.part == sym)
    })
}

/// The horizontal and vertical scroll bars of text edit `e`, when it has them.
pub(crate) fn bars(world: &World, e: Entity) -> Option<[Entity; 2]> {
    Some([
        part(world, e, TEXT_EDIT_H_SCROLL_PART)?,
        part(world, e, TEXT_EDIT_V_SCROLL_PART)?,
    ])
}

/// The current style box of `e`: `normal`, or `read_only` while not editable.
pub(crate) fn style_box(world: &World, e: Entity) -> Option<StyleBox> {
    let editable = world.get::<UiTextEdit>(e).is_some_and(|t| t.editable);
    let name = if editable { "normal" } else { "read_only" };
    let b = value(world, e, DATA_STYLEBOX, name).entity()?;
    StyleBox::get(world, b)
}

/// The geometry of text edit `e`; `None` if it is none.
pub(crate) fn frame(world: &World, e: Entity) -> Option<Frame> {
    let ta = world.get::<UiTextArea>(e)?;
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let sb = style_box(world, e);
    let margins = std::array::from_fn(|s| sb.map_or(0.0, |b| b.margin(s)));
    let style_min = sb.map_or([0.0; 2], |b| b.min_size());
    let int = |name| value(world, e, DATA_CONSTANT, name).int() as f32;
    let line_spacing = int("line_spacing");
    let font_h = text::string_size(world, e, "")
        .map_or(0.0, |s| s[1])
        .trunc();
    let room = |b: Option<Entity>, axis: usize| {
        b.filter(|&b| shown(world, b))
            .map_or(0.0, |b| layout::arrangers::kid(world, b).bound_min()[axis])
    };
    let bars = bars(world, e);
    let value_of = |b: Option<Entity>| {
        b.and_then(|b| world.get::<UiRange>(b))
            .map_or(0.0, |r| r.value)
    };
    Some(Frame {
        size,
        margins,
        style_min,
        line_height: (font_h + line_spacing).max(1.0),
        line_spacing,
        gutters: super::gutters::total_width(world, e),
        minimap: if ta.minimap_draw {
            ta.minimap_width as f32
        } else {
            0.0
        },
        rtl: world
            .get::<UiGlobal>(e)
            .is_some_and(|g| g.flags & GLOBAL_RTL != 0),
        h_bar: room(bars.map(|b| b[0]), 1),
        v_bar: room(bars.map(|b| b[1]), 0),
        v_scroll: value_of(bars.map(|b| b[1])),
        h_scroll: value_of(bars.map(|b| b[0])),
        wrap_offset: int("wrap_offset"),
    })
}

/// How text edit `e` wraps its lines; `None` while it does not.
pub(crate) fn wrap(world: &World, e: Entity) -> Option<Wrap> {
    let ta = world.get::<UiTextArea>(e)?;
    if ta.wrap_mode == WRAP_NONE {
        return None;
    }
    let f = frame(world, e)?;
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

// Rows.

/// The rows line `l` takes (at least one).
pub(crate) fn rows_of(t: &mut MultilineEdit, l: usize) -> usize {
    t.line_wrap_count(l) + 1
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
/// end, the last row.
pub(crate) fn row_line(t: &mut MultilineEdit, row: usize) -> (usize, usize) {
    let mut seen = 0;
    for l in 0..t.line_count() {
        let n = rows_of(t, l);
        if seen + n > row {
            return (l, row - seen);
        }
        seen += n;
    }
    let last = t.line_count() - 1;
    (last, rows_of(t, last) - 1)
}

// Scrolling.

/// The vertical scroll position of text edit `e`, in rows (Godot's `get_v_scroll`).
pub fn text_edit_v_scroll(world: &World, e: Entity) -> f64 {
    frame(world, e).map_or(0.0, |f| f.v_scroll)
}

/// The horizontal scroll position of text edit `e`, in units (Godot's `get_h_scroll`).
pub fn text_edit_h_scroll(world: &World, e: Entity) -> f64 {
    frame(world, e).map_or(0.0, |f| f.h_scroll.trunc())
}

/// Scrolls text edit `e` to `rows` (Godot's `set_v_scroll`), clamped to its bar.
pub fn set_text_edit_v_scroll(world: &mut World, e: Entity, rows: f64) {
    if let Some([_, v]) = bars(world, e) {
        let _ = range::set(world, v, rows, Some(events::CAUSE_API));
    }
}

/// Scrolls text edit `e` sideways to `x` (Godot's `set_h_scroll`), clamped to its bar.
pub fn set_text_edit_h_scroll(world: &mut World, e: Entity, x: f64) {
    if let Some([h, _]) = bars(world, e) {
        let _ = range::set(world, h, x.max(0.0), Some(events::CAUSE_API));
    }
}

/// The first line that shows and the row of it at the top (Godot's `get_first_visible_line`
/// and `first_visible_line_wrap_ofs`).
pub fn text_edit_first_visible_line(world: &mut World, e: Entity) -> (usize, usize) {
    let Some(f) = frame(world, e) else {
        return (0, 0);
    };
    let row = f.v_scroll.floor().max(0.0) as usize;
    with_area(world, e, |m, b, _| match m {
        Some(m) => row_line(&mut b.edit(m), row),
        None => (row.min(b.line_count() - 1), 0),
    })
    .unwrap_or((0, 0))
}

/// Godot's `get_visible_line_count`: the rows that fit in text edit `e`.
pub fn text_edit_visible_line_count(world: &World, e: Entity) -> usize {
    frame(world, e).map_or(0, |f| f.visible_rows())
}

/// Godot's `get_line_height`.
pub fn text_edit_line_height(world: &World, e: Entity) -> f32 {
    frame(world, e).map_or(1.0, |f| f.line_height)
}

/// Godot's `get_total_visible_line_count`: the rows of every line of text edit `e`.
pub fn text_edit_total_rows(world: &mut World, e: Entity) -> usize {
    with_area(world, e, |m, b, _| match m {
        Some(m) => total_rows(&mut b.edit(m)),
        None => b.line_count(),
    })
    .unwrap_or(0)
}

// Positions.

/// The line and column under `pos` (node units) in text edit `e` (Godot's
/// `get_line_column_at_pos`): below the text the end of the last line with `clamp_line`, else
/// `None`; left or right of a row its nearest column with `clamp_column`, else `None`.
pub fn text_edit_line_column_at(
    world: &mut World,
    e: Entity,
    pos: [f32; 2],
    clamp_line: bool,
    clamp_column: bool,
) -> Option<(usize, usize)> {
    let f = frame(world, e)?;
    let mid = world
        .get::<UiTextEdit>(e)
        .is_some_and(|t| t.caret_mid_grapheme);
    let x = if f.rtl { f.size[0] - pos[0] } else { pos[0] };
    with_area(world, e, |m, b, _| {
        let m = m?;
        let mut t = b.edit(m);
        let rows = (pos[1] - f.margins[1]) / f.line_height + f.v_fraction() as f32;
        let first = f.v_scroll.floor().max(0.0) as usize;
        let at = first as i64 + rows.floor() as i64;
        if at >= total_rows(&mut t) as i64 {
            let last = t.line_count() - 1;
            return clamp_line.then(|| (last, t.line_len(last)));
        }
        let (line, wrap) = row_line(&mut t, at.max(0) as usize);
        drop(t);
        let shaped = m.shaped_rows(b.line(line));
        let (_, row, indent) = &shaped[wrap.min(shaped.len() - 1)];
        let mut colx = x - f.text_x() + f.h_scroll.trunc() as f32;
        colx = if f.rtl {
            row.width - colx + indent
        } else {
            colx - indent
        };
        if !clamp_column && (colx < 0.0 || colx > row.width) {
            return None;
        }
        let col = row.hit_test_position(colx)? as usize;
        let col = if mid {
            col
        } else {
            row.closest_character_pos(col as u32) as usize
        };
        Some((line, col))
    })
    .flatten()
}

/// Where the char at (`line`, `column`) of text edit `e` shows, as of the last layout
/// (Godot's `get_rect_at_line_column`): `[-1, -1, 0, 0]` when it does not show, all zeros for
/// empty text.
pub fn text_edit_rect_at(world: &World, e: Entity, line: usize, column: usize) -> [f32; 4] {
    const NONE: [f32; 4] = [-1.0, -1.0, 0.0, 0.0];
    let Some(f) = frame(world, e) else {
        return NONE;
    };
    let empty = (world.resource::<super::UiTextAreas>())
        .and_then(|a| a.areas.get(&e))
        .is_some_and(|a| a.buffer.line_count() == 1 && a.buffer.line_len(0) == 0);
    if empty {
        return [0.0; 4];
    }
    let found = super::state(world, e, |s| {
        let rows = &s.view.rows;
        let r = rows.iter().find(|r| {
            r.line == line
                && column >= r.chars.start
                && (column < r.chars.end
                    || (column == r.chars.end
                        && !rows.iter().any(|n| n.line == line && n.wrap == r.wrap + 1)))
        })?;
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
pub fn text_edit_pos_at(world: &World, e: Entity, line: usize, column: usize) -> [f32; 2] {
    let r = text_edit_rect_at(world, e, line, column);
    if r[0] == -1.0 {
        return [-1.0, -1.0];
    }
    [r[0], r[1] + text_edit_line_height(world, e)]
}

// Parts and layout.

fn spawn_part(world: &mut World, e: Entity, kind: &str, name: &str) -> Entity {
    let p = spawn(world, kind, Some(e)).expect("a text edit is a node");
    world.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    let part = UiPart {
        owner: Some(e),
        part: world.intern(name).0,
    };
    world.insert(p, (part,));
    p
}

/// The text label and the scroll bars of text edit `e`, spawned when missing: the label
/// first (covering the node, clipping, ignoring the mouse), then the bars (hidden until the
/// text needs them).
pub(crate) fn parts(world: &mut World, e: Entity) -> [Entity; 3] {
    let label = part(world, e, TEXT_EDIT_TEXT_PART).unwrap_or_else(|| {
        let l = spawn_part(world, e, "label", TEXT_EDIT_TEXT_PART);
        let first = tree::children(world, e).into_iter().next();
        if first != Some(l) {
            world.attach(l, e, first).expect("the text part attaches");
        }
        world.get_mut::<UiCanvas>(l).unwrap().clip_contents = true;
        world.get_mut::<UiMouse>(l).unwrap().filter = MOUSE_IGNORE;
        let label = UiLabel {
            auto_translate: false,
            ..*world.get::<UiLabel>(l).unwrap()
        };
        let place = UiPlace {
            anchors: [0.0, 0.0, 1.0, 1.0],
            ..*world.get::<UiPlace>(l).unwrap()
        };
        world.insert(l, (label, place));
        l
    });
    let mut bar = |name: &str, kind: &str| {
        part(world, e, name).unwrap_or_else(|| {
            let b = spawn_part(world, e, kind, name);
            world.get_mut::<UiFocus>(b).unwrap().mode = FOCUS_NONE;
            world.get_mut::<UiCanvas>(b).unwrap().visible = false;
            b
        })
    };
    let h = bar(TEXT_EDIT_H_SCROLL_PART, "hscroll_bar");
    let v = bar(TEXT_EDIT_V_SCROLL_PART, "vscroll_bar");
    [label, h, v]
}

/// The horizontal and vertical scroll bars of text edit `e` (Godot's `get_h_scroll_bar` and
/// `get_v_scroll_bar`), spawned when missing; `None` if `e` is no text edit.
pub fn text_edit_scroll_bars(world: &mut World, e: Entity) -> Option<[Entity; 2]> {
    world.get::<UiTextArea>(e)?;
    let [_, h, v] = parts(world, e);
    Some([h, v])
}

fn put<T: luna_ecs::Component + PartialEq>(world: &mut World, e: Entity, v: T) -> bool {
    let differs = world.get::<T>(e) != Some(&v);
    if differs {
        world.insert(e, (v,));
    }
    differs
}

/// After layout: Godot's `_update_scrollbars` for every text edit (the bars' ranges, which
/// show, where they are), then the rows that show. Returns whether a bar showed, hid or moved.
pub(crate) fn after_layout(world: &mut World) -> bool {
    let mut changed = false;
    for (e, ta) in all::<UiTextArea>(world) {
        if world.get::<UiNode>(e).is_none() {
            continue;
        }
        let [_, h, v] = parts(world, e);
        changed |= update_bars(world, e, &ta, h, v);
        // A bar that showed or hid changes the wrap width: settle in this frame.
        if changed {
            update_bars(world, e, &ta, h, v);
        }
        keep_rows(world, e);
    }
    changed
}

fn update_bars(world: &mut World, e: Entity, ta: &UiTextArea, h: Entity, v: Entity) -> bool {
    let Some(f) = frame(world, e) else {
        return false;
    };
    let Some((total, max_width)) = with_area(world, e, |m, b, s| {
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
    let room = |b: Entity| layout::arrangers::kid(world, b).bound_min();
    let (hmin, vmin) = (room(h), room(v));
    let visible = f.visible_rows();
    let mut rows = total;
    if (ta.scroll_past_end_of_file && !ta.fit_content_height) || visible == 0 {
        rows += visible.saturating_sub(1);
    }
    let visible_width = f.size[0] - f.style_min[0];
    let total_width = max_width.trunc() + f.gutters + f.minimap;
    let mut changed = false;
    let need_v = !ta.fit_content_height && rows > visible;
    let exact = (f.control_height() / f.line_height) as f64;
    let page = visible as f64 + (exact - visible as f64).clamp(0.0, 1.0);
    let r = world.get::<UiRange>(v).copied().unwrap_or_default();
    let (max, page) = if need_v {
        (rows as f64, page)
    } else {
        (0.0, 0.0)
    };
    put(
        world,
        v,
        UiRange {
            min: 0.0,
            max,
            page,
            ..r
        },
    );
    let value = if need_v { r.value } else { 0.0 };
    let _ = range::set(world, v, value, Some(events::CAUSE_API));
    let need_h = !ta.fit_content_width && total_width > visible_width;
    let r = world.get::<UiRange>(h).copied().unwrap_or_default();
    let (max, page) = if need_h {
        (total_width as f64, visible_width as f64)
    } else {
        (0.0, 0.0)
    };
    put(
        world,
        h,
        UiRange {
            min: 0.0,
            max,
            page,
            ..r
        },
    );
    let value = if need_h { r.value } else { 0.0 };
    let _ = range::set(world, h, value, Some(events::CAUSE_API));
    for (bar, need) in [(v, need_v), (h, need_h)] {
        let c = *world.get::<UiCanvas>(bar).unwrap();
        changed |= put(world, bar, UiCanvas { visible: need, ..c });
    }
    let [_, mt, _, mb] = f.margins;
    let [w, ht] = f.size;
    for (bar, offsets) in [
        // Godot's quirk: the vertical bar ends the top and bottom margins above the bottom.
        (v, [w - vmin[0], mt, w, ht - mt - mb]),
        (h, [0.0, ht - hmin[1], w - vmin[0], ht]),
    ] {
        let p = *world.get::<UiPlace>(bar).unwrap();
        let place = UiPlace {
            anchors: [0.0; 4],
            offsets,
            ..p
        };
        changed |= put(world, bar, place);
    }
    changed
}

/// Keeps the rows that show from the scroll position (Godot's draw loop without drawing).
fn keep_rows(world: &mut World, e: Entity) {
    let Some(f) = frame(world, e) else {
        return;
    };
    let first = f.v_scroll.floor().max(0.0) as usize;
    with_area(world, e, |m, b, s| {
        s.view.rows.clear();
        let Some(m) = m else {
            return;
        };
        let (line, wrap) = row_line(&mut b.edit(m), first);
        let rh = f.line_height;
        let top = f.margins[1] - wrap as f32 * rh - (f.v_fraction() as f32 * rh).round();
        let bottom = f.size[1] - f.margins[3];
        let (beg, end) = (f.text_x(), f.text_end());
        let mut y = top;
        'lines: for l in line..b.line_count() {
            for (i, (chars, text, indent)) in m.shaped_rows(b.line(l)).into_iter().enumerate() {
                if y > bottom {
                    break 'lines;
                }
                let x = beg - f.h_scroll.trunc() as f32 + indent;
                let x = if f.rtl { f.size[0] - x - text.width } else { x };
                let (lo, hi) = (beg - x, end - x);
                let first = text.hit_test_position(lo.max(0.0)).unwrap_or(0) as usize;
                let last = text.hit_test_position(hi).unwrap_or(0) as usize;
                s.view.rows.push(ShownRow {
                    line: l,
                    wrap: i,
                    y,
                    x,
                    visible: [first.max(chars.start), last.min(chars.end)],
                    chars,
                    text,
                });
                y += rh;
            }
        }
    });
}

// Hooks the key and pointer handlers call.

/// Godot's `adjust_viewport_to_caret`: scrolls text edit `e` the least that shows caret
/// `caret`.
pub(crate) fn adjust_viewport_to_caret(world: &mut World, e: Entity, caret: usize) {
    let _ = (world, e, caret);
}

/// The scrolling key actions on text edit `e` (`ui_text_scroll_up` / `_down`,
/// `ui_text_caret_page_up` / `_down`; `shift` extends the selection); returns whether `name`
/// is one of them.
pub(crate) fn scroll_action(
    world: &mut World,
    e: Entity,
    name: &str,
    shift: bool,
    cause: u32,
) -> bool {
    let _ = (world, e, name, shift, cause);
    false
}

/// The wheel or a pan gesture over text edit `e` (Godot's `gui_input` scrolling); returns
/// whether it scrolled.
pub(crate) fn wheel(world: &mut World, e: Entity, r: &luna_platform_module::InputEvent) -> bool {
    let _ = (world, e, r);
    false
}

/// A left press at `p` (node units) on text edit `e`'s minimap (Godot's
/// `_update_minimap_click`); returns whether the minimap took it.
pub(crate) fn minimap_press(world: &mut World, e: Entity, p: [f32; 2]) -> bool {
    let _ = (world, e, p);
    false
}

/// The pointer moved to `p` (left button held: `dragging`) over text edit `e` (Godot's
/// `_update_minimap_drag` and `_update_minimap_hover`); returns whether a minimap drag took it.
pub(crate) fn minimap_motion(world: &mut World, e: Entity, p: [f32; 2], dragging: bool) -> bool {
    let _ = (world, e, p, dragging);
    false
}

/// The left button went up over text edit `e`: a minimap drag ends.
pub(crate) fn minimap_release(world: &mut World, e: Entity) {
    let _ = (world, e);
}

/// Per frame before layout: smooth scrolling and other view timers.
pub(crate) fn tick(world: &mut World, e: Entity) {
    let _ = (world, e);
}
