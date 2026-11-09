//! Gutters of a text edit (Godot's TextEdit gutters) and other data kept per line.
//!
//! The gutters are the node's `luna-ui::gutters` blob, 16 bytes each in order from the left:
//! name (a symbol, 0 for none), type (`GUTTER_TYPE_*`), width and flags (`GUTTER_*`). What a
//! line shows in each gutter (text, icon, colour, metadata, whether it is clickable) and the
//! line's background colour are module memory that follows the lines as they are inserted and
//! removed; [`set_line_gutter_text`] and the other setters write them.

use luna_ecs::{Entity, World};
use luna_text::TextEvent;

use super::{UiTextArea, state};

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

/// What a line shows in one gutter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GutterCell {
    pub text: String,
    pub icon: Option<Entity>,
    pub color: [f32; 4],
    pub metadata: i64,
    pub clickable: bool,
}

/// Data kept per line: gutter cells and background colours (each line's vector may be short:
/// missing entries are defaults), and the gutter under the pointer.
#[derive(Default)]
pub(crate) struct GutterState {
    pub cells: Vec<Vec<GutterCell>>,
    pub backgrounds: Vec<[f32; 4]>,
    /// (line, gutter) under the pointer.
    pub hovered: Option<(usize, usize)>,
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
