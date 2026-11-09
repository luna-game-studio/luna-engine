//! Gutters of a text edit (Godot's TextEdit gutters) and other data kept per line.
//!
//! The gutters are the node's `luna-ui::gutters` blob, 16 bytes each in order from the left:
//! name (a symbol, 0 for none), type (`GUTTER_TYPE_*`), width and flags (`GUTTER_*`). What a
//! line shows in each gutter (text, icon, colour, metadata, whether it is clickable) and the
//! line's background colour are module memory that follows the lines as they are inserted and
//! removed; [`set_line_gutter_text`] and the other setters write them.

use luna_ecs::{Entity, World};
use luna_text::TextEvent;

use super::{UiTextArea, state, with_area};
use crate::events::{CAUSE_API, emit, event};

/// Blob of a text edit's gutters.
pub const GUTTERS_BLOB: &str = "luna-ui::gutters";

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
/// `from` up to `to` were inserted; with `to` before `from`, lines after `to` up to `from` went).
pub(crate) fn follow_lines(s: &mut GutterState, happened: &[TextEvent]) {
    for ev in happened {
        let &TextEvent::LinesEdited(a, b) = ev else {
            continue;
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
pub fn gutters(world: &World, e: Entity) -> Vec<Gutter> {
    let Some(id) = world.blob_id(GUTTERS_BLOB) else {
        return vec![];
    };
    let words: Vec<u32> = (world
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
pub fn set_gutters(world: &mut World, e: Entity, gutters: &[Gutter]) {
    let mut bytes = Vec::with_capacity(gutters.len() * 16);
    for g in gutters {
        for w in [g.name, g.kind, g.width as u32, g.flags] {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
    }
    let id = world.register_blob(GUTTERS_BLOB);
    if world.blob(e, id) != Some(bytes.as_slice()) {
        world.set_blob(e, id, bytes);
    }
}

/// Godot's `get_total_gutter_width`: the drawn gutters' widths plus their padding (2 once a
/// drawn gutter had width).
pub(crate) fn total_width(world: &World, e: Entity) -> f32 {
    if world.get::<UiTextArea>(e).is_none() {
        return 0.0;
    }
    let width: i32 = (gutters(world, e).iter())
        .filter(|g| g.flags & GUTTER_DRAW != 0 && g.width > 0)
        .map(|g| g.width)
        .sum();
    let padded = width > 0 || state(world, e, |s| s.gutters.padded).unwrap_or(false);
    width as f32 + if padded { 2.0 } else { 0.0 }
}

fn note_padding(world: &mut World, e: Entity) {
    let width: i32 = (gutters(world, e).iter())
        .filter(|g| g.flags & GUTTER_DRAW != 0)
        .map(|g| g.width)
        .sum();
    if width > 0 {
        with_area(world, e, |_, _, s| s.gutters.padded = true);
    }
}

/// Godot's `add_gutter`: a new gutter at `at` (past the end or negative: last) on text edit
/// `e`, its lines' cells empty; emits `gutter_added`. Returns the gutter's index.
pub fn text_edit_add_gutter(world: &mut World, e: Entity, at: i64) -> Option<usize> {
    world.get::<UiTextArea>(e)?;
    let mut all = gutters(world, e);
    let i = if at < 0 || at as usize > all.len() {
        all.len()
    } else {
        at as usize
    };
    all.insert(i, Gutter::default());
    set_gutters(world, e, &all);
    with_area(world, e, |_, _, s| {
        for cells in &mut s.gutters.cells {
            if i <= cells.len() {
                cells.insert(i, GutterCell::default());
            }
        }
    });
    note_padding(world, e);
    let ev = event(world, "gutter_added", CAUSE_API, e);
    emit(world, ev, &[]);
    Some(i)
}

/// Godot's `remove_gutter`: emits `gutter_removed`; false (and nothing) if there is no such
/// gutter.
pub fn text_edit_remove_gutter(world: &mut World, e: Entity, gutter: usize) -> bool {
    let mut all = gutters(world, e);
    if gutter >= all.len() {
        return false;
    }
    all.remove(gutter);
    set_gutters(world, e, &all);
    with_area(world, e, |_, _, s| {
        for cells in &mut s.gutters.cells {
            if gutter < cells.len() {
                cells.remove(gutter);
            }
        }
    });
    let ev = event(world, "gutter_removed", CAUSE_API, e);
    emit(world, ev, &[]);
    true
}

/// Changes gutter `gutter` of text edit `e` (name, type, width, flags); false if there is no
/// such gutter.
pub fn text_edit_set_gutter(
    world: &mut World,
    e: Entity,
    gutter: usize,
    f: impl FnOnce(&mut Gutter),
) -> bool {
    let mut all = gutters(world, e);
    let Some(g) = all.get_mut(gutter) else {
        return false;
    };
    f(g);
    set_gutters(world, e, &all);
    note_padding(world, e);
    true
}

/// Godot's `get_total_gutter_width`.
pub fn text_edit_total_gutter_width(world: &World, e: Entity) -> f32 {
    total_width(world, e)
}

fn line_count(world: &mut World, e: Entity) -> usize {
    with_area(world, e, |_, b, _| b.line_count()).unwrap_or(0)
}

/// What line `line` shows in gutter `gutter` of text edit `e` (empty when either is out of
/// range).
pub fn text_edit_line_gutter(world: &World, e: Entity, line: usize, gutter: usize) -> GutterCell {
    state(world, e, |s| {
        (s.gutters.cells.get(line))
            .and_then(|c| c.get(gutter))
            .cloned()
    })
    .flatten()
    .unwrap_or_default()
}

/// Changes what line `line` shows in gutter `gutter` of text edit `e`; false (and nothing) when
/// either is out of range.
pub fn set_text_edit_line_gutter(
    world: &mut World,
    e: Entity,
    line: usize,
    gutter: usize,
    f: impl FnOnce(&mut GutterCell),
) -> bool {
    let count = gutters(world, e).len();
    if gutter >= count || line >= line_count(world, e) {
        return false;
    }
    with_area(world, e, |_, _, s| {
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
pub fn text_edit_merge_gutters(world: &mut World, e: Entity, from: usize, to: usize) {
    let n = line_count(world, e);
    if from == to || from >= n || to >= n {
        return;
    }
    for (i, g) in gutters(world, e).iter().enumerate() {
        if g.flags & GUTTER_OVERWRITABLE == 0 {
            continue;
        }
        let src = text_edit_line_gutter(world, e, from, i);
        set_text_edit_line_gutter(world, e, to, i, |c| {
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
pub fn text_edit_line_background(world: &World, e: Entity, line: usize) -> [f32; 4] {
    state(world, e, |s| s.gutters.backgrounds.get(line).copied())
        .flatten()
        .unwrap_or_default()
}

/// Godot's `set_line_background_color`; false when there is no line `line`.
pub fn set_text_edit_line_background(
    world: &mut World,
    e: Entity,
    line: usize,
    color: [f32; 4],
) -> bool {
    if line >= line_count(world, e) {
        return false;
    }
    with_area(world, e, |_, _, s| {
        let b = &mut s.gutters.backgrounds;
        if b.len() <= line {
            b.resize(line + 1, [0.0; 4]);
        }
        b[line] = color;
    })
    .is_some()
}
