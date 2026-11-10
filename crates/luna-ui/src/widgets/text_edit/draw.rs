//! Drawing a text edit (Godot's TextEdit `NOTIFICATION_DRAW`).
//!
//! The node draws its `normal` (or `read_only`) box and, focused, its `focus` box. Its text
//! label part draws the rest over the whole node, clipped to it: under the text the background,
//! line background colours, the current lines, the gutters, the selections, the search results
//! and the occurrences of the selected word, and the minimap; the text of the rows that show
//! (in the highlighter's colours, with the IME composition at each caret) and the gutters'
//! text; over it the tab and space marks, the carets and the composition's underline.

use std::hash::{Hash, Hasher};

use luna_ecs::{Entity, Registry, component};
use luna_text::{
    MultilineBuffer, Paragraph, SEARCH_MATCH_CASE, SEARCH_WHOLE_WORDS, ShapedText, TextStyle,
};

use super::gutters::{
    GUTTER_DRAW, GUTTER_TYPE_CUSTOM, GUTTER_TYPE_ICON, GUTTER_TYPE_STRING, gutters,
};
use super::view::{self, Frame, ShownRow};
use super::{CARET_TYPE_BLOCK, CARETS_BLOB, HIGHLIGHTS_BLOB, SEARCH_TEXT_BLOB, UiTextArea, now};
use crate::draw::DrawList;
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, value};
use crate::text::{LabelStyle, TEXT_BLOB};
use crate::widgets::code_edit;
use crate::widgets::label::GlyphDraw;
use crate::widgets::line_edit::UiTextEdit;
use crate::*;

component! {
    /// On a text edit's text part: a digest of what it draws, written when that changes so
    /// the part draws again.
    #[derive(Default)]
    pub struct UiTextEditPaint { pub key: u64 }
}

/// Minimap rows are 2 units high with 1 unit between them; chars are 1 unit wide.
const MINIMAP_ROW: f32 = 3.0;

/// The text edit whose text part `e` is.
fn owner(registry: &Registry, e: Entity) -> Option<Entity> {
    let p = registry.get::<UiPart>(e)?;
    let owner = p.owner?;
    registry.get::<UiTextArea>(owner)?;
    (registry.symbol_name(luna_ecs::Symbol(p.part)) == Some(view::TEXT_EDIT_TEXT_PART))
        .then_some(owner)
}

/// Whether label `e` is a text edit's text part (it draws the text edit's text).
pub(crate) fn is_text(registry: &Registry, e: Entity) -> bool {
    owner(registry, e).is_some()
}

/// The node whose theme text part `e` draws with.
pub(crate) fn style_source(registry: &Registry, e: Entity) -> Option<Entity> {
    owner(registry, e)
}

/// Whether node `e` draws as a text edit.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiTextArea>(e).is_some()
}

fn color(registry: &Registry, e: Entity, name: &str) -> [f32; 4] {
    value(registry, e, DATA_COLOR, name).color()
}

/// What a text edit draws under its parts: its box and focus box; for its text part, what
/// shows under the text.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    if let Some(te) = owner(registry, e) {
        return under_text(registry, te);
    }
    let (Some(_), Some(t)) = (registry.get::<UiTextArea>(e), registry.get::<UiTextEdit>(e)) else {
        return vec![];
    };
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut out = DrawList::new();
    let name = if t.editable { "normal" } else { "read_only" };
    if let Some(b) = value(registry, e, DATA_STYLEBOX, name).entity() {
        out.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    let state = registry.get::<UiState>(e).map_or(0, |s| s.flags);
    if state & STATE_FOCUS_VISIBLE != 0
        && let Some(b) = value(registry, e, DATA_STYLEBOX, "focus").entity()
    {
        out.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    out.to_bytes()
}

/// What drawing reads of text edit `e`'s state.
pub(crate) struct Shown {
    rows: Vec<ShownRow>,
    pub(crate) b: MultilineBuffer,
    backgrounds: Vec<[f32; 4]>,
    pub(crate) cells: Vec<Vec<super::GutterCell>>,
    ime: (String, [u32; 2]),
    blink_reset: f64,
    minimap_first: usize,
    hovering_minimap: bool,
    dragging_minimap: bool,
}

fn shown(registry: &Registry, e: Entity) -> Option<Shown> {
    let areas = super::AREAS.read(registry)?;
    let a = areas.areas.get(&e)?;
    let s = &a.state;
    let (ime, sel) = s.keys.ime();
    Some(Shown {
        rows: s.view.rows.clone(),
        b: a.buffer.clone(),
        backgrounds: s.gutters.backgrounds.clone(),
        cells: s.gutters.cells.clone(),
        ime: (ime.to_string(), sel),
        blink_reset: s.blink_reset,
        minimap_first: s.minimap_first,
        hovering_minimap: s.view.hovering_minimap,
        dragging_minimap: s.view.dragging_minimap,
    })
}

/// The columns of row `r` caret `c` of `b` selects.
fn selected(b: &MultilineBuffer, c: usize, r: &ShownRow) -> Option<(usize, usize)> {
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

/// `rect` cut to the text's margins `beg`..`end`; `None` when nothing is left.
fn clip(mut rect: [f32; 4], beg: f32, end: f32) -> Option<[f32; 4]> {
    if rect[0] + rect[2] <= beg || rect[0] > end {
        return None;
    }
    if rect[0] < beg {
        rect[2] -= beg - rect[0];
        rect[0] = beg;
    } else if rect[0] + rect[2] > end {
        rect[2] = end - rect[0];
    }
    Some(rect)
}

/// The columns where `key` occurs in `line` (Godot's `_get_column_pos_of_word`): as `flags`
/// (`SEARCH_MATCH_CASE`, `SEARCH_WHOLE_WORDS`) say, without overlaps.
pub(crate) fn occurrences(line: &str, key: &str, flags: u32) -> Vec<usize> {
    let fold = |s: &str| -> Vec<char> {
        if flags & SEARCH_MATCH_CASE != 0 {
            s.chars().collect()
        } else {
            s.chars().flat_map(char::to_lowercase).collect()
        }
    };
    let (text, key) = (fold(line), fold(key));
    let (n, k) = (text.len(), key.len());
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut c = 0;
    while k > 0 && c + k <= n {
        let whole = flags & SEARCH_WHOLE_WORDS == 0
            || ((c == 0 || !word(text[c - 1])) && (c + k == n || !word(text[c + k])));
        if text[c..c + k] == key[..] && whole {
            out.push(c);
            c += k;
        } else {
            c += 1;
        }
    }
    out
}

/// The rows of row `r` covering columns `a`..`z`, as rects in the node.
fn spans(r: &ShownRow, a: usize, z: usize, height: f32) -> Vec<[f32; 4]> {
    let (a, z) = (a.max(r.chars.start), z.min(r.chars.end));
    if a >= z {
        return vec![];
    }
    (r.text.selection(a as u32, z as u32).into_iter())
        .map(|s| [r.x + s.start, r.y, s.end - s.start, height])
        .collect()
}

/// `text` shaped in node `e`'s theme font.
pub(crate) fn shape_str(registry: &Registry, e: Entity, s: &str) -> Option<ShapedText> {
    let (t, font, size) = text::theme_font(registry, e)?;
    let db = t.db();
    let mut p = Paragraph::new();
    p.add_text(s, TextStyle::new(font, size));
    Some(p.shape(db).clone())
}

/// The left edge of each drawn gutter of text edit `e`, with its index.
fn gutter_offsets(registry: &Registry, e: Entity, f: &Frame) -> Vec<(usize, f32, super::Gutter)> {
    let mut x = f.margins[0].ceil();
    let mut out = Vec::new();
    for (i, g) in gutters(registry, e).into_iter().enumerate() {
        if g.flags & GUTTER_DRAW == 0 || g.width <= 0 {
            continue;
        }
        out.push((i, x, g));
        x += g.width as f32;
    }
    out
}

fn under_text(registry: &Registry, e: Entity) -> Vec<u8> {
    let mut out = DrawList::new();
    let (Some(f), Some(s), Some(ta)) = (
        view::frame(registry, e),
        shown(registry, e),
        registry.get::<UiTextArea>(e),
    ) else {
        return out.to_bytes();
    };
    let b = &s.b;
    let (beg, end) = (f.text_x(), f.text_end());
    let size = f.size;
    let rh = f.line_height;
    let background = color(registry, e, "background_color");
    if background[3] > 0.01 {
        out.rect([0.0, 0.0, size[0], size[1]], background, true, -1.0, false);
    }
    if ta.minimap_draw && f.minimap > 0.0 {
        minimap(registry, e, &f, &s, &mut out);
    }
    crate::widgets::code_edit_assist::draw_guidelines(registry, e, &f, &mut out);
    let current = color(registry, e, "current_line_color");
    let carets_rows: Vec<(usize, usize)> = (0..b.caret_count())
        .map(|c| (b.caret_line(c), caret_row(&s.rows, b, c)))
        .collect();
    let drawn_gutters = gutter_offsets(registry, e, &f);
    let sel_color = color(registry, e, "selection_color");
    let search_color = color(registry, e, "search_result_color");
    let search_border = color(registry, e, "search_result_border_color");
    let word_color = color(registry, e, "word_highlighted_color");
    let search = String::from_utf8_lossy(
        registry
            .blob_id(SEARCH_TEXT_BLOB)
            .and_then(|id| registry.blob(e, id))
            .unwrap_or_default(),
    )
    .into_owned();
    let highlighted = b.selected_text(Some(0));
    let occurrences_on = ta.highlight_all_occurrences && !highlighted.trim().is_empty();
    let space = text::string_size(registry, e, " ").map_or(0.0, |s| s[0]);
    for r in &s.rows {
        let line_bg = s.backgrounds.get(r.line).copied().unwrap_or_default();
        if line_bg[3] > 0.0 {
            out.rect([beg, r.y, end - beg, rh], line_bg, true, -1.0, false);
        }
        code_edit::draw_line_background(
            registry,
            e,
            b,
            r.line,
            [beg, r.y, end - beg, rh],
            &mut out,
        );
        if ta.highlight_current_line && carets_rows.contains(&(r.line, r.wrap)) {
            out.rect([0.0, r.y, end, rh], current, true, -1.0, false);
        }
        if r.wrap == 0 {
            for &(g, x, gutter) in &drawn_gutters {
                let region = [x, r.y, gutter.width as f32, rh];
                if gutter.kind == GUTTER_TYPE_CUSTOM {
                    code_edit::draw_gutter(registry, e, &s, gutter, g, r.line, region, &mut out);
                }
                if gutter.kind != GUTTER_TYPE_ICON {
                    continue;
                }
                let cell = s.cells.get(r.line).and_then(|c| c.get(g));
                let Some((icon, tint)) = cell.and_then(|c| Some((c.icon?, c.color))) else {
                    continue;
                };
                if let Some(rect) = icon_rect(registry, icon, [x, r.y, gutter.width as f32, rh]) {
                    out.texture_rect(icon, rect, false, tint, false);
                }
            }
        }
        let last_row = !s
            .rows
            .iter()
            .any(|n| n.line == r.line && n.wrap == r.wrap + 1)
            && r.chars.end == b.line_len(r.line);
        if last_row {
            code_edit::draw_folded_end(registry, e, b, r, [beg, end, rh], &mut out);
        }
        for c in 0..b.caret_count() {
            let Some((a, z)) = selected(b, c, r) else {
                continue;
            };
            let mut sel = r.text.selection(a as u32, z as u32);
            if last_row && r.line < b.selection_to(c).0 {
                // The selection goes on past the line's end.
                let w = r.text.width;
                sel.push(w..w + space);
            }
            for x in sel {
                let rect = [x.start.ceil() + r.x, r.y, x.end.ceil() - x.start.ceil(), rh];
                if let Some(rect) = clip(rect, beg, end) {
                    out.rect(rect, sel_color, true, -1.0, false);
                }
            }
        }
        let line = b.line(r.line);
        if !search.is_empty() {
            for col in occurrences(line, &search, ta.search_flags) {
                let n = search.chars().count();
                for rect in spans(r, col, col + n, rh) {
                    if let Some(rect) = clip(rect, beg, end) {
                        out.rect(rect, search_color, true, -1.0, false);
                        out.rect(rect, search_border, false, 1.0, false);
                    }
                }
            }
        }
        if occurrences_on {
            let flags = SEARCH_MATCH_CASE | SEARCH_WHOLE_WORDS;
            for col in occurrences(line, &highlighted, flags) {
                let n = highlighted.chars().count();
                for rect in spans(r, col, col + n, rh) {
                    if let Some(rect) = clip(rect, beg, end) {
                        out.rect(rect, word_color, true, -1.0, false);
                    }
                }
            }
        }
    }
    out.to_bytes()
}

/// The size of texture `t` in texels; `None` for none or an empty one.
pub(crate) fn texture_size(registry: &Registry, t: Entity) -> Option<[f32; 2]> {
    let t = registry.get::<crate::draw::UiTexture>(t)?;
    (t.width > 0 && t.height > 0).then_some([t.width as f32, t.height as f32])
}

/// Godot's gutter icon rect: the cell less a sixth on each side, at the icon's aspect ratio.
fn icon_rect(registry: &Registry, icon: Entity, cell: [f32; 4]) -> Option<[f32; 4]> {
    let [w, h] = texture_size(registry, icon)?;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let (hp, vp) = ((cell[2] / 6.0).trunc(), (cell[3] / 6.0).trunc());
    let mut r = [
        cell[0] + hp,
        cell[1] + vp,
        cell[2] - 2.0 * hp,
        cell[3] - 2.0 * vp,
    ];
    let (icon_ratio, cell_ratio) = (w / h, r[2] / r[3]);
    if cell_ratio > icon_ratio {
        let rw = (r[3] * icon_ratio).floor();
        r[0] += (r[2] - rw) / 2.0;
        r[2] = rw;
    } else {
        let rh = (r[2] / icon_ratio).floor();
        r[1] += (r[3] - rh) / 2.0;
        r[3] = rh;
    }
    Some(r)
}

/// The wrap row caret `c` is on.
fn caret_row(rows: &[ShownRow], b: &MultilineBuffer, c: usize) -> usize {
    let (line, col) = (b.caret_line(c), b.caret_column(c));
    let mut on: Vec<&ShownRow> = rows.iter().filter(|r| r.line == line).collect();
    on.sort_by_key(|r| r.wrap);
    on.iter()
        .find(|r| col < r.chars.end)
        .or(on.last())
        .map_or(0, |r| r.wrap)
}

/// The minimap (Godot's): the viewport's band, then each line as runs of its chars, 1 unit
/// per char, in the highlighter's colours at 60 % alpha.
fn minimap(registry: &Registry, e: Entity, f: &Frame, s: &Shown, out: &mut DrawList) {
    let Some(ta) = registry.get::<UiTextArea>(e) else {
        return;
    };
    let editable = registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable);
    let x0 = f.text_end() + 2.0;
    let width = f.minimap;
    let first = s.rows.first().map_or(0, |r| r.line);
    let mut band = color(registry, e, "caret_color");
    band[3] = if s.dragging_minimap {
        0.25
    } else if s.hovering_minimap {
        0.175
    } else {
        0.1
    };
    // shortcut: one minimap row per line, wrapped lines too; follow wrap rows when the
    // minimap must match wrapped text row by row.
    let band_y = first.saturating_sub(s.minimap_first) as f32 * MINIMAP_ROW;
    let band_h = f.visible_rows() as f32 * MINIMAP_ROW;
    out.rect([x0, band_y, width, band_h], band, true, -1.0, false);
    let base = if editable {
        color(registry, e, "font_color")
    } else {
        color(registry, e, "font_readonly_color")
    };
    let current = color(registry, e, "current_line_color");
    let lines = view::text_edit_minimap_visible_lines(registry, e);
    let caret_lines: Vec<usize> = (0..s.b.caret_count()).map(|c| s.b.caret_line(c)).collect();
    let highlights = highlights(registry, e);
    for i in 0..lines {
        let line = s.minimap_first + i;
        if line >= s.b.line_count() {
            break;
        }
        let y = i as f32 * MINIMAP_ROW;
        let bg = s.backgrounds.get(line).copied().unwrap_or_default();
        if bg != [0.0; 4] {
            out.rect(
                [x0, y, width, 2.0],
                [bg[0], bg[1], bg[2], 1.0],
                true,
                -1.0,
                false,
            );
        } else if ta.highlight_current_line && caret_lines.contains(&line) {
            out.rect([x0, y, width, 2.0], current, true, -1.0, false);
        }
        let chars: Vec<char> = s.b.line(line).chars().collect();
        let mut x = 0.0f32;
        let mut col = 0usize;
        let mut tab_align = 0usize;
        while col < chars.len() && x < width {
            let c = chars[col];
            if c == ' ' || c == '\t' {
                if c == '\t' {
                    let tab = ta.tab_size.max(1) as usize;
                    x += (tab - tab_align % tab) as f32;
                    tab_align = 0;
                } else {
                    x += 1.0;
                    tab_align += 1;
                }
                col += 1;
                continue;
            }
            let run_color = |col: usize| {
                let mut c = highlight_at(&highlights, line, col).unwrap_or(base);
                if !editable {
                    c[3] = c[3].min(base[3]);
                }
                [c[0], c[1], c[2], c[3] * 0.6]
            };
            let tint = run_color(col);
            let start = x;
            while col < chars.len() && !matches!(chars[col], ' ' | '\t') && x < width {
                if run_color(col) != tint {
                    break;
                }
                x += 1.0;
                col += 1;
                tab_align += 1;
            }
            out.rect([x0 + start, y, x - start, 2.0], tint, true, -1.0, false);
        }
    }
}

/// The highlighter's colour runs of text edit `e`: (line, column, colour), sorted.
fn highlights(registry: &Registry, e: Entity) -> Vec<(usize, usize, [f32; 4])> {
    let Some(bytes) = registry
        .blob_id(HIGHLIGHTS_BLOB)
        .and_then(|id| registry.blob(e, id))
    else {
        return vec![];
    };
    let words: Vec<u32> = (bytes.as_chunks::<4>().0.iter())
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    let mut out: Vec<(usize, usize, [f32; 4])> = (words.as_chunks::<6>().0.iter())
        .map(|&[l, c, r, g, b, a]| {
            let rgba = [r, g, b, a].map(f32::from_bits);
            (l as usize, c as usize, rgba)
        })
        .collect();
    out.sort_by_key(|&(l, c, _)| (l, c));
    out
}

/// The highlighter's colour at (`line`, `col`): the last run starting at or before it.
fn highlight_at(h: &[(usize, usize, [f32; 4])], line: usize, col: usize) -> Option<[f32; 4]> {
    let from = h.partition_point(|&(l, _, _)| l < line);
    (h[from..].iter())
        .take_while(|&&(l, c, _)| l == line && c <= col)
        .last()
        .map(|&(_, _, c)| c)
}

/// The baseline of row `r` (Godot's `ofs_y` after centring the text in the row).
fn baseline(r: &ShownRow, row_height: f32) -> f32 {
    let h = r.text.ascent + r.text.descent;
    r.y + (row_height - h) / 2.0 + r.text.ascent
}

pub(crate) fn push_glyphs(
    out: &mut Vec<GlyphDraw>,
    t: &ShapedText,
    at: [f32; 2],
    mut color: impl FnMut(&luna_text::Glyph, f32) -> Option<[f32; 4]>,
) {
    let mut pen = at[0];
    for g in &t.glyphs {
        for _ in 0..g.repeat {
            if let Some(c) = color(g, pen) {
                out.push(GlyphDraw {
                    font: g.font,
                    id: g.id,
                    size: g.size,
                    flags: g.flags,
                    at: [pen + g.offset[0], at[1] + g.offset[1]],
                    color: c,
                    outline: 0.0,
                });
            }
            pen += g.advance;
        }
    }
}

/// The IME composition shaped for text edit `e`, when there is one.
fn ime_text(registry: &Registry, e: Entity, s: &Shown) -> Option<ShapedText> {
    (!s.ime.0.is_empty())
        .then(|| shape_str(registry, e, &s.ime.0))
        .flatten()
}

/// The x where caret column `col` of row `r` is drawn, the composition's width added after
/// carets before it on the row.
fn ime_shift(r: &ShownRow, b: &MultilineBuffer, ime_w: f32, col: usize) -> f32 {
    let before = (0..b.caret_count())
        .filter(|&c| b.caret_line(c) == r.line)
        .map(|c| b.caret_column(c))
        .filter(|&c| c >= r.chars.start && c <= r.chars.end && c < col)
        .count();
    before as f32 * ime_w
}

/// The glyphs of text part `e`: the rows that show, coloured, the composition at each caret
/// and the gutters' text.
pub(crate) fn text_draws(
    registry: &Registry,
    e: Entity,
    _size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let te = owner(registry, e)?;
    let style = text::shape(registry, e)?.style;
    let f = view::frame(registry, te)?;
    let s = shown(registry, te)?;
    let b = &s.b;
    let t = registry.get::<UiTextEdit>(te)?;
    let base = if t.editable {
        color(registry, te, "font_color")
    } else {
        color(registry, te, "font_readonly_color")
    };
    let selected_color = color(registry, te, "font_selected_color");
    let highlights = highlights(registry, te);
    let ime = ime_text(registry, te, &s);
    let ime_w = ime.as_ref().map_or(0.0, |t| t.width);
    let (beg, end) = (f.text_x(), f.text_end());
    let drawn_gutters = gutter_offsets(registry, te, &f);
    let mut out = Vec::new();
    for r in &s.rows {
        let y = baseline(r, f.line_height);
        push_glyphs(&mut out, &r.text, [r.x, y], |g, pen| {
            let start = g.cluster.start as usize;
            let pen = pen + ime_shift(r, b, ime_w, start + 1);
            if pen < beg || pen + g.advance > end {
                return None;
            }
            let sel = (0..b.caret_count())
                .filter_map(|c| selected(b, c, r))
                .any(|(a, z)| start >= a && (g.cluster.end as usize) <= z);
            let mut c = highlight_at(&highlights, r.line, start).unwrap_or(base);
            if !t.editable && c[3] > base[3] {
                c[3] = base[3];
            }
            Some(if sel && selected_color[3] != 0.0 {
                selected_color
            } else {
                c
            })
        });
        // The shift above is per glyph; glyphs after a caret move right by the composition.
        if let Some(it) = &ime {
            for c in 0..b.caret_count() {
                let col = b.caret_column(c);
                if b.caret_line(c) != r.line || col < r.chars.start || col > r.chars.end {
                    continue;
                }
                let x = r.x + view::caret_x(&r.text, col) + ime_shift(r, b, ime_w, col);
                push_glyphs(&mut out, it, [x, y], |_, pen| {
                    (pen >= beg && pen <= end).then_some(base)
                });
            }
        }
        if r.wrap == 0 {
            for &(g, x, gutter) in &drawn_gutters {
                if gutter.kind == GUTTER_TYPE_CUSTOM {
                    let region = [x, r.y, gutter.width as f32, f.line_height];
                    code_edit::gutter_glyphs(registry, te, &s, gutter, g, r.line, region, &mut out);
                }
                if gutter.kind != GUTTER_TYPE_STRING {
                    continue;
                }
                let Some(cell) = s.cells.get(r.line).and_then(|c| c.get(g)) else {
                    continue;
                };
                if cell.text.is_empty() {
                    continue;
                }
                let Some(gt) = shape_str(registry, te, &cell.text) else {
                    continue;
                };
                let h = gt.ascent + gt.descent;
                let gy = r.y + ((f.line_height - h) / 2.0).trunc() + gt.ascent;
                push_glyphs(&mut out, &gt, [x, gy], |_, _| Some(cell.color));
            }
        }
    }
    Some((style, out))
}

/// Whether text edit `te`'s carets show now: focused (and editable, or drawn while not),
/// and not in the off half of a blink.
fn carets_shown(registry: &Registry, te: Entity, s: &Shown) -> bool {
    let (Some(t), Some(ta)) = (
        registry.get::<UiTextEdit>(te),
        registry.get::<UiTextArea>(te),
    ) else {
        return false;
    };
    if t.caret_force_displayed {
        return true;
    }
    let focused = registry
        .get::<UiState>(te)
        .is_some_and(|s| s.flags & STATE_FOCUSED != 0);
    let draw = focused && (t.editable || ta.caret_draw_when_editable_disabled);
    let interval = ta.caret_blink_interval.max(0.01) as f64;
    let on =
        !ta.caret_blink || ((now(registry) - s.blink_reset) / interval).floor() as i64 % 2 == 0;
    draw && on
}

/// What text part `e` draws over its text: tab and space marks, the carets and the
/// composition's underline.
pub(crate) fn over(registry: &Registry, e: Entity) -> Vec<u8> {
    let mut out = DrawList::new();
    let Some(te) = owner(registry, e) else {
        return vec![];
    };
    let (Some(f), Some(s), Some(ta)) = (
        view::frame(registry, te),
        shown(registry, te),
        registry.get::<UiTextArea>(te),
    ) else {
        return vec![];
    };
    let b = &s.b;
    let (beg, end) = (f.text_x(), f.text_end());
    let editable = registry.get::<UiTextEdit>(te).is_some_and(|t| t.editable);
    let base = if editable {
        color(registry, te, "font_color")
    } else {
        color(registry, te, "font_readonly_color")
    };
    let ime = ime_text(registry, te, &s);
    let ime_w = ime.as_ref().map_or(0.0, |t| t.width);
    if ta.draw_tabs || ta.draw_spaces {
        marks(registry, te, &f, &s, ta, base, ime_w, &mut out);
    }
    crate::widgets::code_edit_assist::draw_lookup(registry, te, &f, &s.rows, b, &mut out);
    let caret_w = value(registry, te, DATA_CONSTANT, "caret_width")
        .int()
        .max(1) as f32;
    let caret_color = color(registry, te, "caret_color");
    let font_h = text::string_size(registry, te, "").map_or(f.line_height, |s| s[1]);
    let shown_now = carets_shown(registry, te, &s);
    let block = ta.caret_type == CARET_TYPE_BLOCK || ta.overtype;
    for r in &s.rows {
        let y = baseline(r, f.line_height);
        let last = !s
            .rows
            .iter()
            .any(|n| n.line == r.line && n.wrap == r.wrap + 1);
        for c in 0..b.caret_count() {
            let (line, col) = (b.caret_line(c), b.caret_column(c));
            let on_row = line == r.line
                && col >= r.chars.start
                && (col < r.chars.end || (last && col == r.chars.end));
            if !on_row {
                continue;
            }
            let shift = ime_shift(r, b, ime_w, col);
            if let Some(it) = &ime {
                // The composition's underline, and its caret where it says.
                let x = r.x + view::caret_x(&r.text, col) + shift;
                let ul = [x, y + it.descent - caret_w, it.width, caret_w];
                if let Some(rect) = clip(ul, beg, end) {
                    out.rect(rect, caret_color, true, -1.0, false);
                }
                let at = s.ime.1[0] as usize;
                let cx = x + view::caret_x(it, at);
                if shown_now && cx >= beg && cx <= end {
                    out.rect(
                        [cx, y - it.ascent, caret_w, font_h],
                        caret_color,
                        true,
                        -1.0,
                        false,
                    );
                }
                continue;
            }
            if !shown_now {
                continue;
            }
            for rect in caret_rects(registry, te, r, col, y, caret_w, font_h, block, ta.overtype) {
                let rect = [rect[0] + shift, rect[1], rect[2], rect[3]];
                if rect[0] < beg || rect[0] > end {
                    continue;
                }
                if block && !ta.overtype {
                    out.rect(rect, caret_color, false, 1.0, false);
                } else {
                    out.rect(rect, caret_color, true, -1.0, false);
                }
            }
        }
    }
    out.to_bytes()
}

/// The rects of the caret at column `col` of row `r` (baseline `y`): a line on each side of
/// a split caret; a block (or an overtype underline) the width of the char after it.
#[allow(clippy::too_many_arguments)]
fn caret_rects(
    registry: &Registry,
    te: Entity,
    r: &ShownRow,
    col: usize,
    y: f32,
    caret_w: f32,
    font_h: f32,
    block: bool,
    overtype: bool,
) -> Vec<[f32; 4]> {
    if r.text.glyphs.is_empty() {
        let w = if block { caret_w * 4.0 } else { caret_w };
        let rect = [r.x, y - (font_h / 2.0).trunc(), w, font_h];
        return vec![if overtype {
            [rect[0], rect[1] + rect[3], w, caret_w]
        } else {
            rect
        }];
    }
    let carets = r.text.carets(col as u32);
    if !block {
        return [carets.leading, carets.trailing]
            .into_iter()
            .flatten()
            .map(|c| [r.x + c.x, y + c.y, caret_w, c.height])
            .collect();
    }
    let Some(lead) = carets.leading.or(carets.trailing) else {
        return vec![];
    };
    let x = r.x + lead.x;
    let next = r.text.selection(col as u32, col as u32 + 1);
    let w = match next.first() {
        Some(s) if col < r.chars.end => s.end - s.start,
        _ if lead.x.ceil() >= r.text.width => {
            text::string_size(registry, te, "m").map_or(3.0 * caret_w, |s| s[0])
        }
        _ => 3.0 * caret_w,
    };
    if overtype {
        vec![[x, y + r.text.descent, w, caret_w]]
    } else {
        vec![[x, y - r.text.ascent, w, font_h]]
    }
}

/// Godot's tab and space marks: the theme's `tab` and `space` icons centred on those chars.
#[allow(clippy::too_many_arguments)]
fn marks(
    registry: &Registry,
    te: Entity,
    f: &Frame,
    s: &Shown,
    ta: &UiTextArea,
    tint: [f32; 4],
    ime_w: f32,
    out: &mut DrawList,
) {
    let (beg, end) = (f.text_x(), f.text_end());
    let icon = |name: &str| value(registry, te, DATA_ICON, name).entity();
    let (tab, space) = (icon("tab"), icon("space"));
    for r in &s.rows {
        let line: Vec<char> = s.b.line(r.line).chars().collect();
        for col in r.chars.clone() {
            let mark = match line.get(col) {
                Some('\t') if ta.draw_tabs => tab,
                Some(' ') if ta.draw_spaces => space,
                _ => None,
            };
            let Some(m) = mark else { continue };
            let Some([w, h]) = texture_size(registry, m) else {
                continue;
            };
            let Some(x) = spans(r, col, col + 1, f.line_height).first().map(|s| s[0]) else {
                continue;
            };
            let x = x + ime_shift(r, &s.b, ime_w, col + 1);
            let cw = r.text.selection(col as u32, col as u32 + 1);
            let cw = cw.first().map_or(w, |s| s.end - s.start);
            let at = [
                x + ((cw - w) / 2.0).trunc(),
                r.y + ((f.line_height - h) / 2.0).trunc(),
            ];
            if at[0] >= beg && at[0] + w <= end {
                out.texture(m, at, tint);
            }
        }
    }
}

/// A digest of what text edit `e`'s text part draws.
fn paint_key(registry: &mut Registry, e: Entity) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    for name in [
        TEXT_BLOB,
        CARETS_BLOB,
        super::gutters::GUTTERS_BLOB,
        SEARCH_TEXT_BLOB,
        HIGHLIGHTS_BLOB,
    ] {
        let id = registry.register_blob(name);
        registry.blob(e, id).hash(&mut h);
    }
    let w: &Registry = registry;
    format!("{:?}", w.get::<UiTextArea>(e)).hash(&mut h);
    format!("{:?}", w.get::<UiTextEdit>(e)).hash(&mut h);
    w.get::<UiState>(e).map(|s| s.flags).hash(&mut h);
    code_edit::paint_key(w, e).hash(&mut h);
    w.get::<UiRect>(e)
        .map(|r| r.size.map(f32::to_bits))
        .hash(&mut h);
    if let Some(f) = view::frame(w, e) {
        (f.v_scroll.to_bits(), f.h_scroll.to_bits()).hash(&mut h);
    }
    if let Some(s) = shown(w, e) {
        carets_shown(w, e, &s).hash(&mut h);
        format!("{:?}{:?}", s.backgrounds, s.cells).hash(&mut h);
        s.ime.hash(&mut h);
        (s.minimap_first, s.hovering_minimap, s.dragging_minimap).hash(&mut h);
        for r in &s.rows {
            (r.line, r.wrap, r.y.to_bits(), r.x.to_bits()).hash(&mut h);
        }
    }
    h.finish()
}

/// After layout: keeps the minimap's first line and marks the text part of every text edit
/// whose drawing changed.
pub(crate) fn after_layout(registry: &mut Registry) {
    for (e, ta) in all::<UiTextArea>(registry) {
        let Some(part) = view::part(registry, e, view::TEXT_EDIT_TEXT_PART) else {
            continue;
        };
        if ta.minimap_draw
            && let Some(f) = view::frame(registry, e)
        {
            let first = view::text_edit_minimap_line_at(registry, e, [f.text_end() + 3.0, 0.0]);
            if super::state(registry, e, |s| s.minimap_first) != Some(first) {
                super::with_area(registry, e, |_, _, s| s.minimap_first = first);
            }
        }
        let key = paint_key(registry, e);
        if registry.get::<UiTextEditPaint>(part).map(|p| p.key) != Some(key) {
            registry.insert(part, (UiTextEditPaint { key },));
        }
        crate::widgets::code_edit_assist::after_layout(registry, e);
    }
}
