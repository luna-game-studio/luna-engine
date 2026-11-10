//! Gutters of a text edit (Godot's TextEdit gutters) and other data kept per line.
//!
//! The gutters are the node's `luna-ui::gutters` blob, 16 bytes each in order from the left:
//! name (a symbol, 0 for none), type (`GUTTER_TYPE_*`), width and flags (`GUTTER_*`). What a
//! line shows in each gutter (text, icon, colour, metadata, whether it is clickable) is the
//! `luna-ui::line_gutters` blob and each line's background colour the
//! `luna-ui::line_backgrounds` blob; `luna.ui` moves both with their lines as lines are
//! inserted and removed, and with their gutters as gutters are added and removed.

use luna_ecs::{Entity, Registry};
use luna_text::TextEvent;

use super::{UiTextArea, state, with_area};
use crate::events::{CAUSE_API, emit, event};

/// Blob of a text edit's gutters.
pub const GUTTERS_BLOB: &str = "luna-ui::gutters";
/// Blob of what a text edit's lines show in its gutters: per cell that is not empty, in order
/// of line then gutter, little-endian: line (`u32`), gutter (`u32`), icon (entity bits, 0 for
/// none), colour (four `f32`s), metadata (`i64`), clickable (`u32`), the text's length in
/// bytes (`u32`) and the UTF-8 text, padded with zeros to four bytes.
pub const LINE_GUTTERS_BLOB: &str = "luna-ui::line_gutters";
/// Blob of a text edit's line background colours: four little-endian `f32`s (RGBA) per line
/// from the first; lines past its end are transparent.
pub const LINE_BACKGROUNDS_BLOB: &str = "luna-ui::line_backgrounds";

/// Gutter types (Godot's `GutterType`).
pub const GUTTER_TYPE_STRING: u32 = 0;
pub const GUTTER_TYPE_ICON: u32 = 1;
pub const GUTTER_TYPE_CUSTOM: u32 = 2;

/// Gutter flags: drawn, clickable, overwritten when a line is joined into the one above.
pub const GUTTER_DRAW: u32 = 1;
pub const GUTTER_CLICKABLE: u32 = 2;
pub const GUTTER_OVERWRITABLE: u32 = 4;

/// A gutter as its blob record says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gutter {
    pub name: u32,
    pub kind: u32,
    pub width: i32,
    pub flags: u32,
}

impl Default for Gutter {
    /// Godot's new gutter: a 24 units wide, drawn string gutter.
    fn default() -> Self {
        Gutter {
            name: 0,
            kind: GUTTER_TYPE_STRING,
            width: 24,
            flags: GUTTER_DRAW,
        }
    }
}

/// What a line shows in one gutter: text or an icon drawn in `color`, and data for the game.
#[derive(Clone, Debug, PartialEq)]
pub struct GutterCell {
    pub text: String,
    pub icon: Option<Entity>,
    pub color: [f32; 4],
    pub metadata: i64,
    pub clickable: bool,
}

impl Default for GutterCell {
    /// Godot's empty cell: drawn white.
    fn default() -> Self {
        GutterCell {
            text: String::new(),
            icon: None,
            color: [1.0; 4],
            metadata: 0,
            clickable: false,
        }
    }
}

/// Data kept per line: gutter cells and background colours (each line's vector may be short:
/// missing entries are defaults), and the gutter under the pointer.
#[derive(Default)]
pub(crate) struct GutterState {
    pub cells: Vec<Vec<GutterCell>>,
    pub backgrounds: Vec<[f32; 4]>,
    /// Godot keeps the gutter padding once a gutter had width.
    pub padded: bool,
}

/// Inserts or removes per-line data as the lines were (`LinesEdited(from, to)`: lines after
/// `from` up to `to` were inserted; with `to` before `from`, lines after `to` up to `from` went),
/// moves a line's data down with it and drops it all on a clear.
pub(crate) fn follow_lines(s: &mut GutterState, happened: &[TextEvent]) {
    for ev in happened {
        let (a, b) = match *ev {
            TextEvent::LinesEdited(a, b) => (a, b),
            // The line's data went to the empty line its `LinesEdited` inserted below it.
            TextEvent::LineMovedDown(l) => {
                if l + 1 < s.cells.len() {
                    s.cells.swap(l, l + 1);
                }
                if l + 1 < s.backgrounds.len() {
                    s.backgrounds.swap(l, l + 1);
                }
                continue;
            }
            TextEvent::LinesCleared => {
                s.cells.clear();
                s.backgrounds.clear();
                continue;
            }
            _ => continue,
        };
        if b > a {
            let at = a + 1;
            if at <= s.cells.len() {
                s.cells.splice(at..at, (a..b).map(|_| Vec::new()));
            }
            if at <= s.backgrounds.len() {
                s.backgrounds.splice(at..at, (a..b).map(|_| [0.0; 4]));
            }
        } else if a > b {
            let gone = |len: usize| (b + 1).min(len)..(a + 1).min(len);
            let r = gone(s.cells.len());
            s.cells.drain(r);
            let r = gone(s.backgrounds.len());
            s.backgrounds.drain(r);
        }
    }
}

/// The gutters of text edit `e`, from the left.
pub fn gutters(registry: &Registry, e: Entity) -> Vec<Gutter> {
    let Some(id) = registry.blob_id(GUTTERS_BLOB) else {
        return vec![];
    };
    let words: Vec<u32> = (registry
        .blob(e, id)
        .unwrap_or_default()
        .as_chunks::<4>()
        .0
        .iter())
    .map(|w| u32::from_le_bytes(*w))
    .collect();
    (words.as_chunks::<4>().0.iter())
        .map(|&[name, kind, width, flags]| Gutter {
            name,
            kind,
            width: width as i32,
            flags,
        })
        .collect()
}

/// Writes the gutters of text edit `e`.
pub fn set_gutters(registry: &mut Registry, e: Entity, gutters: &[Gutter]) {
    let mut bytes = Vec::with_capacity(gutters.len() * 16);
    for g in gutters {
        for w in [g.name, g.kind, g.width as u32, g.flags] {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
    }
    let id = registry.register_blob(GUTTERS_BLOB);
    if registry.blob(e, id) != Some(bytes.as_slice()) {
        registry.set_blob(e, id, bytes);
    }
}

/// Godot's `get_total_gutter_width`: the drawn gutters' widths plus their padding (2 once a
/// drawn gutter had width).
pub(crate) fn total_width(registry: &Registry, e: Entity) -> f32 {
    if registry.get::<UiTextArea>(e).is_none() {
        return 0.0;
    }
    let width: i32 = (gutters(registry, e).iter())
        .filter(|g| g.flags & GUTTER_DRAW != 0 && g.width > 0)
        .map(|g| g.width)
        .sum();
    let padded = width > 0 || state(registry, e, |s| s.gutters.padded).unwrap_or(false);
    width as f32 + if padded { 2.0 } else { 0.0 }
}

fn note_padding(registry: &mut Registry, e: Entity) {
    let width: i32 = (gutters(registry, e).iter())
        .filter(|g| g.flags & GUTTER_DRAW != 0)
        .map(|g| g.width)
        .sum();
    if width > 0 {
        with_area(registry, e, |_, _, s| s.gutters.padded = true);
    }
}

/// Godot's `add_gutter`: a new gutter at `at` (past the end or negative: last) on text edit
/// `e`, its lines' cells empty; emits `gutter_added`. Returns the gutter's index.
pub fn text_edit_add_gutter(registry: &mut Registry, e: Entity, at: i64) -> Option<usize> {
    registry.get::<UiTextArea>(e)?;
    let mut all = gutters(registry, e);
    let i = if at < 0 || at as usize > all.len() {
        all.len()
    } else {
        at as usize
    };
    all.insert(i, Gutter::default());
    set_gutters(registry, e, &all);
    with_area(registry, e, |_, _, s| {
        for cells in &mut s.gutters.cells {
            if i <= cells.len() {
                cells.insert(i, GutterCell::default());
            }
        }
    });
    note_padding(registry, e);
    let ev = event(registry, "gutter_added", CAUSE_API, e);
    emit(registry, ev, &[]);
    Some(i)
}

/// Godot's `remove_gutter`: emits `gutter_removed`; false (and nothing) if there is no such
/// gutter.
pub fn text_edit_remove_gutter(registry: &mut Registry, e: Entity, gutter: usize) -> bool {
    let mut all = gutters(registry, e);
    if gutter >= all.len() {
        return false;
    }
    all.remove(gutter);
    set_gutters(registry, e, &all);
    with_area(registry, e, |_, _, s| {
        for cells in &mut s.gutters.cells {
            if gutter < cells.len() {
                cells.remove(gutter);
            }
        }
    });
    let ev = event(registry, "gutter_removed", CAUSE_API, e);
    emit(registry, ev, &[]);
    true
}

/// Changes gutter `gutter` of text edit `e` (name, type, width, flags); false if there is no
/// such gutter.
pub fn text_edit_set_gutter(
    registry: &mut Registry,
    e: Entity,
    gutter: usize,
    f: impl FnOnce(&mut Gutter),
) -> bool {
    let mut all = gutters(registry, e);
    let Some(g) = all.get_mut(gutter) else {
        return false;
    };
    f(g);
    set_gutters(registry, e, &all);
    note_padding(registry, e);
    true
}

/// Godot's `get_total_gutter_width`.
pub fn text_edit_total_gutter_width(registry: &Registry, e: Entity) -> f32 {
    total_width(registry, e)
}

fn line_count(registry: &mut Registry, e: Entity) -> usize {
    with_area(registry, e, |_, b, _| b.line_count()).unwrap_or(0)
}

/// What line `line` shows in gutter `gutter` of text edit `e` (empty when either is out of
/// range).
pub fn text_edit_line_gutter(
    registry: &Registry,
    e: Entity,
    line: usize,
    gutter: usize,
) -> GutterCell {
    let bytes = registry
        .blob_id(LINE_GUTTERS_BLOB)
        .and_then(|id| registry.blob(e, id));
    let cells = cells_from(bytes.unwrap_or_default());
    (cells.get(line).and_then(|c| c.get(gutter)).cloned()).unwrap_or_default()
}

/// Changes what line `line` shows in gutter `gutter` of text edit `e`; false (and nothing) when
/// either is out of range.
pub fn set_text_edit_line_gutter(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    gutter: usize,
    f: impl FnOnce(&mut GutterCell),
) -> bool {
    let count = gutters(registry, e).len();
    if gutter >= count || line >= line_count(registry, e) {
        return false;
    }
    with_area(registry, e, |_, _, s| {
        let cells = &mut s.gutters.cells;
        if cells.len() <= line {
            cells.resize_with(line + 1, Vec::new);
        }
        if cells[line].len() < count {
            cells[line].resize_with(count, GutterCell::default);
        }
        f(&mut cells[line][gutter]);
    })
    .is_some()
}

/// Godot's `merge_gutters`: the overwritable gutters' text, icon, colour, metadata and
/// clickability of line `from` that are set go to line `to`.
pub fn text_edit_merge_gutters(registry: &mut Registry, e: Entity, from: usize, to: usize) {
    let n = line_count(registry, e);
    if from == to || from >= n || to >= n {
        return;
    }
    for (i, g) in gutters(registry, e).iter().enumerate() {
        if g.flags & GUTTER_OVERWRITABLE == 0 {
            continue;
        }
        let src = text_edit_line_gutter(registry, e, from, i);
        set_text_edit_line_gutter(registry, e, to, i, |c| {
            if !src.text.is_empty() {
                (c.text, c.color) = (src.text.clone(), src.color);
            }
            if src.icon.is_some() {
                (c.icon, c.color) = (src.icon, src.color);
            }
            if src.metadata != 0 {
                c.metadata = src.metadata;
            }
            c.clickable |= src.clickable;
        });
    }
}

/// Line `line`'s background colour on text edit `e` (transparent when unset).
pub fn text_edit_line_background(registry: &Registry, e: Entity, line: usize) -> [f32; 4] {
    let bytes = registry
        .blob_id(LINE_BACKGROUNDS_BLOB)
        .and_then(|id| registry.blob(e, id));
    (backgrounds_from(bytes.unwrap_or_default())
        .get(line)
        .copied())
    .unwrap_or_default()
}

/// Godot's `set_line_background_color`; false when there is no line `line`.
pub fn set_text_edit_line_background(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    color: [f32; 4],
) -> bool {
    if line >= line_count(registry, e) {
        return false;
    }
    with_area(registry, e, |_, _, s| {
        let b = &mut s.gutters.backgrounds;
        if b.len() <= line {
            b.resize(line + 1, [0.0; 4]);
        }
        b[line] = color;
    })
    .is_some()
}

/// The `luna-ui::line_gutters` bytes of `cells`.
pub(crate) fn cells_bytes(cells: &[Vec<GutterCell>]) -> Vec<u8> {
    let empty = GutterCell::default();
    let mut out = Vec::new();
    for (line, row) in cells.iter().enumerate() {
        for (gutter, c) in row.iter().enumerate() {
            if *c == empty {
                continue;
            }
            out.extend((line as u32).to_le_bytes());
            out.extend((gutter as u32).to_le_bytes());
            out.extend(c.icon.map_or(0, Entity::to_bits).to_le_bytes());
            for v in c.color {
                out.extend(v.to_le_bytes());
            }
            out.extend(c.metadata.to_le_bytes());
            out.extend((c.clickable as u32).to_le_bytes());
            out.extend((c.text.len() as u32).to_le_bytes());
            out.extend(c.text.as_bytes());
            out.resize(out.len().next_multiple_of(4), 0);
        }
    }
    out
}

/// The cells `luna-ui::line_gutters` bytes describe; a cut-off record ends them.
pub(crate) fn cells_from(bytes: &[u8]) -> Vec<Vec<GutterCell>> {
    let mut cells: Vec<Vec<GutterCell>> = Vec::new();
    let mut at = 0;
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let u64_at = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
    while at + 48 <= bytes.len() {
        let (line, gutter) = (u32_at(at) as usize, u32_at(at + 4) as usize);
        let len = u32_at(at + 44) as usize;
        if at + 48 + len > bytes.len() {
            break;
        }
        let cell = GutterCell {
            icon: Entity::from_bits(u64_at(at + 8)),
            color: [0, 1, 2, 3].map(|k| f32::from_bits(u32_at(at + 16 + 4 * k))),
            metadata: u64_at(at + 32) as i64,
            clickable: u32_at(at + 40) != 0,
            text: String::from_utf8_lossy(&bytes[at + 48..at + 48 + len]).into_owned(),
        };
        if cells.len() <= line {
            cells.resize_with(line + 1, Vec::new);
        }
        if cells[line].len() <= gutter {
            cells[line].resize_with(gutter + 1, GutterCell::default);
        }
        cells[line][gutter] = cell;
        at = (at + 48 + len).next_multiple_of(4);
    }
    cells
}

/// The `luna-ui::line_backgrounds` bytes of `colors`, without the transparent tail.
pub(crate) fn backgrounds_bytes(colors: &[[f32; 4]]) -> Vec<u8> {
    let n = colors
        .iter()
        .rposition(|c| *c != [0.0; 4])
        .map_or(0, |i| i + 1);
    colors[..n]
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// The colours `luna-ui::line_backgrounds` bytes describe.
pub(crate) fn backgrounds_from(bytes: &[u8]) -> Vec<[f32; 4]> {
    (bytes.as_chunks::<16>().0.iter())
        .map(|c| [0, 1, 2, 3].map(|k| f32::from_le_bytes(c[4 * k..4 * k + 4].try_into().unwrap())))
        .collect()
}
