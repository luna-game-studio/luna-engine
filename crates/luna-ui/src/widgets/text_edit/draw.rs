//! Drawing a text edit (Godot's TextEdit `NOTIFICATION_DRAW`).
//!
//! The node draws its `normal` (or `read_only`) box and, focused, its `focus` box. Its text
//! label part draws the rest over the whole node, clipped to it: under the text the
//! selections; the text of the rows that show; over it the carets.

use std::hash::{Hash, Hasher};

use luna_ecs::{Entity, World, component};

use super::view::{self, ShownRow};
use super::{CARETS_BLOB, UiTextArea, UiTextAreas};
use crate::draw::DrawList;
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_STYLEBOX, value};
use crate::text::{LabelStyle, TEXT_BLOB};
use crate::widgets::label::GlyphDraw;
use crate::widgets::line_edit::UiTextEdit;
use crate::*;

component! {
    /// On a text edit's text part: a digest of what it draws, written when that changes so
    /// the part draws again.
    #[derive(Default)]
    pub struct UiTextEditPaint { pub key: u64 }
}

/// The text edit whose text part `e` is.
fn owner(world: &World, e: Entity) -> Option<Entity> {
    let p = world.get::<UiPart>(e)?;
    let owner = p.owner?;
    world.get::<UiTextArea>(owner)?;
    (world.symbol_name(luna_ecs::Symbol(p.part)) == Some(view::TEXT_EDIT_TEXT_PART))
        .then_some(owner)
}

/// Whether label `e` is a text edit's text part (it draws the text edit's text).
pub(crate) fn is_text(world: &World, e: Entity) -> bool {
    owner(world, e).is_some()
}

/// The node whose theme text part `e` draws with.
pub(crate) fn style_source(world: &World, e: Entity) -> Option<Entity> {
    owner(world, e)
}

/// Whether node `e` draws as a text edit.
pub(crate) fn draws(world: &World, e: Entity) -> bool {
    world.get::<UiTextArea>(e).is_some()
}

fn color(world: &World, e: Entity, name: &str) -> [f32; 4] {
    value(world, e, DATA_COLOR, name).color()
}

/// What a text edit draws under its parts: its box and focus box; for its text part, what
/// shows under the text.
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    if let Some(te) = owner(world, e) {
        return under_text(world, te);
    }
    let (Some(_), Some(t)) = (world.get::<UiTextArea>(e), world.get::<UiTextEdit>(e)) else {
        return vec![];
    };
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut out = DrawList::new();
    let name = if t.editable { "normal" } else { "read_only" };
    if let Some(b) = value(world, e, DATA_STYLEBOX, name).entity() {
        out.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    let state = world.get::<UiState>(e).map_or(0, |s| s.flags);
    if state & STATE_FOCUS_VISIBLE != 0
        && let Some(b) = value(world, e, DATA_STYLEBOX, "focus").entity()
    {
        out.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    out.to_bytes()
}

/// The rows that show and the carets of text edit `e`.
fn shown(world: &World, e: Entity) -> Option<(Vec<ShownRow>, luna_text::MultilineBuffer)> {
    let a = world.resource::<UiTextAreas>()?.areas.get(&e)?;
    Some((a.state.view.rows.clone(), a.buffer.clone()))
}

/// The columns of row `r` caret `c` of `b` selects.
fn selected(b: &luna_text::MultilineBuffer, c: usize, r: &ShownRow) -> Option<(usize, usize)> {
    if !b.has_selection(Some(c)) {
        return None;
    }
    let (from, to) = (b.selection_from(c), b.selection_to(c));
    if r.line < from.0 || r.line > to.0 {
        return None;
    }
    let a = if r.line > from.0 {
        r.chars.start
    } else {
        from.1
    };
    let z = if r.line < to.0 { r.chars.end } else { to.1 };
    Some((a.max(r.chars.start), z.min(r.chars.end)))
}

fn under_text(world: &World, e: Entity) -> Vec<u8> {
    let mut out = DrawList::new();
    let (Some(f), Some((rows, b))) = (view::frame(world, e), shown(world, e)) else {
        return out.to_bytes();
    };
    let (beg, end) = (f.text_x(), f.text_end());
    let size = f.size;
    let background = color(world, e, "background_color");
    if background[3] > 0.01 {
        out.rect([0.0, 0.0, size[0], size[1]], background, true, -1.0, false);
    }
    let sel_color = color(world, e, "selection_color");
    let space = text::string_size(world, e, " ").map_or(0.0, |s| s[0]);
    let rh = f.line_height;
    for r in &rows {
        let last_row = !rows
            .iter()
            .any(|n| n.line == r.line && n.wrap == r.wrap + 1)
            && r.chars.end == b.line_len(r.line);
        for c in 0..b.caret_count() {
            let Some((a, z)) = selected(&b, c, r) else {
                continue;
            };
            let mut sel = r.text.selection(a as u32, z as u32);
            if last_row && r.line < b.selection_to(c).0 {
                // The selection goes on past the line's end.
                let w = r.text.width;
                sel.push(w..w + space);
            }
            for s in sel {
                let x = s.start.ceil() + r.x;
                let mut rect = [x, r.y, s.end.ceil() - s.start.ceil(), rh];
                if rect[0] + rect[2] <= beg || rect[0] > end {
                    continue;
                }
                if rect[0] < beg {
                    rect[2] -= beg - rect[0];
                    rect[0] = beg;
                } else if rect[0] + rect[2] > end {
                    rect[2] = end - rect[0];
                }
                out.rect(rect, sel_color, true, -1.0, false);
            }
        }
    }
    out.to_bytes()
}

/// The baseline of row `r` (Godot's `ofs_y` after centring the text in the row).
fn baseline(r: &ShownRow, row_height: f32) -> f32 {
    let h = r.text.ascent + r.text.descent;
    r.y + (row_height - h) / 2.0 + r.text.ascent
}

/// The glyphs of text part `e`: the rows that show, coloured.
pub(crate) fn text_draws(
    world: &World,
    e: Entity,
    _size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let te = owner(world, e)?;
    let style = text::shape(world, e)?.style;
    let f = view::frame(world, te)?;
    let (rows, b) = shown(world, te)?;
    let t = world.get::<UiTextEdit>(te)?;
    let base = if t.editable {
        color(world, te, "font_color")
    } else {
        color(world, te, "font_readonly_color")
    };
    let selected_color = color(world, te, "font_selected_color");
    let (beg, end) = (f.text_x(), f.text_end());
    let mut out = Vec::new();
    for r in &rows {
        let y = baseline(r, f.line_height);
        let mut pen = r.x;
        for g in &r.text.glyphs {
            for _ in 0..g.repeat {
                let inside = pen >= beg && pen + g.advance <= end;
                let start = g.cluster.start as usize;
                let selected = (0..b.caret_count())
                    .filter_map(|c| selected(&b, c, r))
                    .any(|(a, z)| start >= a && (g.cluster.end as usize) <= z);
                let color = if selected && selected_color[3] != 0.0 {
                    selected_color
                } else {
                    base
                };
                if inside {
                    out.push(GlyphDraw {
                        font: g.font,
                        id: g.id,
                        size: g.size,
                        flags: g.flags,
                        at: [pen + g.offset[0], y + g.offset[1]],
                        color,
                        outline: 0.0,
                    });
                }
                pen += g.advance;
            }
        }
    }
    Some((style, out))
}

/// What text part `e` draws over its text: the carets.
pub(crate) fn over(world: &World, e: Entity) -> Vec<u8> {
    let mut out = DrawList::new();
    let Some(te) = owner(world, e) else {
        return vec![];
    };
    let (Some(f), Some((rows, b)), Some(t), Some(ta)) = (
        view::frame(world, te),
        shown(world, te),
        world.get::<UiTextEdit>(te),
        world.get::<UiTextArea>(te),
    ) else {
        return vec![];
    };
    let focused = world
        .get::<UiState>(te)
        .is_some_and(|s| s.flags & STATE_FOCUSED != 0);
    let draw = if t.editable {
        focused
    } else {
        focused && ta.caret_draw_when_editable_disabled
    };
    if !(draw || t.caret_force_displayed) {
        return vec![];
    }
    let (beg, end) = (f.text_x(), f.text_end());
    let caret_w = value(world, te, DATA_CONSTANT, "caret_width").int().max(1) as f32;
    let caret_color = color(world, te, "caret_color");
    let font_h = text::string_size(world, te, "").map_or(f.line_height, |s| s[1]);
    for r in &rows {
        let y = baseline(r, f.line_height);
        for c in 0..b.caret_count() {
            let (line, col) = (b.caret_line(c), b.caret_column(c));
            let last = !rows
                .iter()
                .any(|n| n.line == r.line && n.wrap == r.wrap + 1);
            let on_row = line == r.line
                && col >= r.chars.start
                && (col < r.chars.end || (last && col == r.chars.end));
            if !on_row {
                continue;
            }
            let carets = r.text.carets(col as u32);
            let rects: Vec<[f32; 4]> = if r.text.glyphs.is_empty() {
                vec![[r.x, y - (font_h / 2.0).trunc(), caret_w, font_h]]
            } else {
                [carets.leading, carets.trailing]
                    .into_iter()
                    .flatten()
                    .map(|c| [r.x + c.x, y + c.y, caret_w, c.height])
                    .collect()
            };
            for rect in rects {
                if rect[0] >= beg && rect[0] <= end {
                    out.rect(rect, caret_color, true, -1.0, false);
                }
            }
        }
    }
    out.to_bytes()
}

/// A digest of what text edit `e`'s text part draws.
fn paint_key(world: &mut World, e: Entity) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    for name in [TEXT_BLOB, CARETS_BLOB] {
        let id = world.register_blob(name);
        world.blob(e, id).hash(&mut h);
    }
    let w: &World = world;
    format!("{:?}", w.get::<UiTextArea>(e)).hash(&mut h);
    format!("{:?}", w.get::<UiTextEdit>(e)).hash(&mut h);
    w.get::<UiState>(e).map(|s| s.flags).hash(&mut h);
    w.get::<UiRect>(e)
        .map(|r| r.size.map(f32::to_bits))
        .hash(&mut h);
    if let Some(f) = view::frame(w, e) {
        (f.v_scroll.to_bits(), f.h_scroll.to_bits()).hash(&mut h);
    }
    super::state(w, e, |s| {
        for r in &s.view.rows {
            (r.line, r.wrap, r.y.to_bits(), r.x.to_bits()).hash(&mut h);
        }
    });
    h.finish()
}

/// After layout: marks the text part of every text edit whose drawing changed.
pub(crate) fn after_layout(world: &mut World) {
    for (e, _) in all::<UiTextArea>(world) {
        let Some(part) = view::part(world, e, view::TEXT_EDIT_TEXT_PART) else {
            continue;
        };
        let key = paint_key(world, e);
        if world.get::<UiTextEditPaint>(part).map(|p| p.key) != Some(key) {
            world.insert(part, (UiTextEditPaint { key },));
        }
    }
}
