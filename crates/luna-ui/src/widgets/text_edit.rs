//! Text edits (`text_edit`, Godot's TextEdit): multi-line text with carets, selections, undo
//! and search.
//!
//! The text is the node's `luna-ui::text` blob and its carets the `luna-ui::carets` blob; the
//! editing model is a `luna_text::MultilineBuffer` kept per node in the Registry resource
//! [`UiTextAreas`] with its undo history. Code edits through [`text_edit`], which hands it the
//! buffer measured in the node's theme font and turns what the edit did into events:
//! `lines_edited_from` (`i0` from, `i1` to) and `text_set` at once, `text_changed` and
//! `caret_changed` once at the end of the frame. A text or carets blob written from outside is
//! applied before the next edit and layout without events: the text as Godot's `set_text`
//! (undoable), the carets clamped to the text.

use std::collections::HashMap;

use luna_ecs::{Entity, Registry, component};
use luna_text::{
    Caret, ColumnMetrics, LineCache, LineMetrics, MultilineBuffer, MultilineEdit, SelectionMode,
    ShapedMetrics, TextEvent, TextStyle,
};

use super::line_edit::{CURSOR_IBEAM, UiTextEdit};
use crate::events::{CAUSE_API, Pending, emit, event};
use crate::text::TEXT_BLOB;
use crate::*;

pub(crate) mod draw;
pub mod gutters;
pub(crate) mod keys;
pub(crate) mod mouse;
pub mod view;

pub use gutters::*;
pub use keys::{text_edit_copy, text_edit_cut, text_edit_paste};
pub use mouse::{
    text_edit_hovered_gutter, text_edit_is_dragging_cursor, text_edit_menu_option,
    text_edit_paste_primary,
};
pub use view::*;

/// Blob of a text edit's carets: per caret five little-endian `u32`s (line, column, selection
/// origin line, origin column, 1 while it has a selection), the main caret first.
pub const CARETS_BLOB: &str = "luna-ui::carets";
/// Blob of a text edit's own word separators (UTF-8), used with `use_custom_word_separators`.
pub const WORD_SEPARATORS_BLOB: &str = "luna-ui::word_separators";
/// Blob of the text a text edit highlights as search results (UTF-8), matched as
/// `UiTextArea::search_flags` say.
pub const SEARCH_TEXT_BLOB: &str = "luna-ui::search_text";
/// Blob of a text edit's highlighter colours (Godot's syntax highlighter output): records of
/// line and column (little-endian `u32`s) and an RGBA colour (four `f32`s), sorted by line and
/// column; each colours its line from its column to the next record. A highlighter system
/// writes it again when `lines_edited_from` reports changed lines.
pub const HIGHLIGHTS_BLOB: &str = "luna-ui::highlights";

/// [`TextEditAction`] actions.
pub const ACTION_UNDO: u32 = 0;
pub const ACTION_REDO: u32 = 1;
pub const ACTION_CLEAR_UNDO_HISTORY: u32 = 2;
pub const ACTION_TAG_SAVED_VERSION: u32 = 3;
pub const ACTION_SELECT_ALL: u32 = 4;
pub const ACTION_DESELECT: u32 = 5;
pub const ACTION_DELETE_SELECTION: u32 = 6;
pub const ACTION_SELECT_WORD_UNDER_CARET: u32 = 7;
pub const ACTION_ADD_SELECTION_FOR_NEXT_OCCURRENCE: u32 = 8;
pub const ACTION_SKIP_SELECTION_FOR_NEXT_OCCURRENCE: u32 = 9;
pub const ACTION_ADD_CARET_BELOW: u32 = 10;
pub const ACTION_ADD_CARET_ABOVE: u32 = 11;
pub const ACTION_REMOVE_SECONDARY_CARETS: u32 = 12;
pub const ACTION_CLEAR: u32 = 13;

/// `UiTextArea::wrap_mode` values (Godot's `LineWrappingMode`).
pub const WRAP_NONE: u8 = 0;
pub const WRAP_BOUNDARY: u8 = 1;
/// `UiTextArea::caret_type` values (Godot's `CaretType`).
pub const CARET_TYPE_LINE: u8 = 0;
pub const CARET_TYPE_BLOCK: u8 = 1;
/// `UiTextArea::selection_mode` values (Godot's `SelectionMode`).
pub const SELECTION_MODE_NONE: u8 = 0;
pub const SELECTION_MODE_SHIFT: u8 = 1;
pub const SELECTION_MODE_POINTER: u8 = 2;
pub const SELECTION_MODE_WORD: u8 = 3;
pub const SELECTION_MODE_LINE: u8 = 4;

component! {
    /// A text edit's own options (Godot's TextEdit properties beyond the shared
    /// [`UiTextEdit`]): columns per tab (`tab_size`, 0 counts as 4), several carets
    /// (`caret_multiple`), and which chars end words besides whitespace (Godot's default
    /// separators, the `luna-ui::word_separators` blob).
    ///
    /// The view: `wrap_mode` (`WRAP_*`) breaking lines as `autowrap_mode` (`text::AUTOWRAP_*`)
    /// says, wrapped rows indented like their line (`indent_wrapped_lines`), scrolling past the
    /// last line (`scroll_past_end_of_file`), smoothly at `v_scroll_speed` rows a second
    /// (`scroll_smooth`), the minimum size growing with the text (`fit_content_width`,
    /// `fit_content_height`), the minimap (`minimap_draw`, `minimap_width`), highlights of the
    /// caret's line and of the selected word's occurrences, tab, space and control char marks,
    /// and the caret's look (`caret_type`, `CARET_TYPE_*`; blinking every
    /// `caret_blink_interval` seconds while `caret_blink`; drawn while not editable with
    /// `caret_draw_when_editable_disabled`).
    ///
    /// Input: Tab types a tab while `tab_input_mode` (`ui_focus_mode` toggles it), typing
    /// replaces chars while `overtype` (Insert toggles it), a right click moves the caret first
    /// (`caret_move_on_right_click`), copying or cutting with nothing selected takes whole lines
    /// (`empty_selection_clipboard`); the `luna-ui::search_text` blob is highlighted as
    /// `search_flags` (`luna_text::SEARCH_*`) say, the text coloured as the
    /// `luna-ui::highlights` blob says. Gutters are the `luna-ui::gutters` blob, what lines show
    /// in them the `luna-ui::line_gutters` blob, line colours the `luna-ui::line_backgrounds`
    /// blob.
    ///
    /// `luna.ui` writes the rest: the `version` of the last edit, the version tagged as saved,
    /// whether there is something to undo or redo, and the `selection_mode`
    /// (`SELECTION_MODE_*`).
    pub struct UiTextArea {
        pub version: u32,
        pub saved_version: u32,
        pub tab_size: u32,
        pub search_flags: u32,
        pub minimap_width: i32,
        pub v_scroll_speed: f32,
        pub caret_blink_interval: f32,
        pub wrap_mode: u8,
        pub autowrap_mode: u8,
        pub caret_type: u8,
        pub selection_mode: u8,
        pub caret_multiple: bool,
        pub use_default_word_separators: bool,
        pub use_custom_word_separators: bool,
        pub has_undo: bool,
        pub has_redo: bool,
        pub indent_wrapped_lines: bool,
        pub tab_input_mode: bool,
        pub overtype: bool,
        pub scroll_past_end_of_file: bool,
        pub scroll_smooth: bool,
        pub fit_content_width: bool,
        pub fit_content_height: bool,
        pub minimap_draw: bool,
        pub highlight_current_line: bool,
        pub highlight_all_occurrences: bool,
        pub draw_tabs: bool,
        pub draw_spaces: bool,
        pub draw_control_chars: bool,
        pub caret_blink: bool,
        pub caret_move_on_right_click: bool,
        pub caret_draw_when_editable_disabled: bool,
        pub empty_selection_clipboard: bool,
    }
}

impl Default for UiTextArea {
    fn default() -> Self {
        UiTextArea {
            version: 0,
            saved_version: 0,
            tab_size: 4,
            search_flags: 0,
            minimap_width: 80,
            v_scroll_speed: 80.0,
            caret_blink_interval: 0.65,
            wrap_mode: WRAP_NONE,
            autowrap_mode: text::AUTOWRAP_WORD_SMART,
            caret_type: CARET_TYPE_LINE,
            selection_mode: SELECTION_MODE_NONE,
            caret_multiple: true,
            use_default_word_separators: true,
            use_custom_word_separators: false,
            has_undo: false,
            has_redo: false,
            indent_wrapped_lines: false,
            tab_input_mode: true,
            overtype: false,
            scroll_past_end_of_file: false,
            scroll_smooth: false,
            fit_content_width: false,
            fit_content_height: false,
            minimap_draw: false,
            highlight_current_line: false,
            highlight_all_occurrences: false,
            draw_tabs: false,
            draw_spaces: false,
            draw_control_chars: false,
            caret_blink: false,
            caret_move_on_right_click: true,
            caret_draw_when_editable_disabled: false,
            empty_selection_clipboard: true,
        }
    }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `select`.
    #[derive(Default)]
    pub struct TextEditSelect {
        pub node: Option<Entity>,
        pub origin_line: i32,
        pub origin_column: i32,
        pub caret_line: i32,
        pub caret_column: i32,
        pub caret: i32,
    }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `add_caret`.
    #[derive(Default)]
    pub struct TextEditAddCaret { pub node: Option<Entity>, pub line: i32, pub column: i32 }
}

component! {
    /// Output of `luna.ui.text_edit.v1` `add_caret`: the new caret's index, -1 when none was
    /// added.
    #[derive(Default)]
    pub struct TextEditCaretIndex { pub index: i32 }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `remove_text`.
    #[derive(Default)]
    pub struct TextEditRange {
        pub node: Option<Entity>,
        pub from_line: i32,
        pub from_column: i32,
        pub to_line: i32,
        pub to_column: i32,
    }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `action`.
    #[derive(Default)]
    pub struct TextEditAction { pub node: Option<Entity>, pub action: u32 }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `add_gutter`.
    #[derive(Default)]
    pub struct TextEditGutterAt { pub node: Option<Entity>, pub at: i32 }
}

component! {
    /// Output of `luna.ui.text_edit.v1` `add_gutter`: the new gutter's index.
    #[derive(Default)]
    pub struct TextEditGutterIndex { pub index: i32 }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `remove_gutter`.
    #[derive(Default)]
    pub struct TextEditGutter { pub node: Option<Entity>, pub gutter: i32 }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `merge_gutters`.
    #[derive(Default)]
    pub struct TextEditLines { pub node: Option<Entity>, pub from_line: i32, pub to_line: i32 }
}

component! {
    /// Input of `luna.ui.text_edit.v1` `clipboard`: `op` is a `CLIPBOARD_*` operation.
    #[derive(Default)]
    pub struct TextEditClipboard { pub node: Option<Entity>, pub op: u32 }
}

/// [`TextEditClipboard`] operations.
pub const CLIPBOARD_CUT: u32 = 0;
pub const CLIPBOARD_COPY: u32 = 1;
pub const CLIPBOARD_PASTE: u32 = 2;
pub const CLIPBOARD_PASTE_PRIMARY: u32 = 3;

component! {
    /// Output of the `luna.ui.text_edit.v1` entries that return nothing.
    #[derive(Default)]
    pub struct TextEditDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.text_edit.v1`: selections, carets, removing text and the
    /// editing actions from any module.
    pub mod text_edit_api = "luna.ui.text_edit.v1", minor 1 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn select(TextEditSelect) -> TextEditDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn add_caret(TextEditAddCaret) -> TextEditCaretIndex;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn remove_text(TextEditRange) -> TextEditDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn action(TextEditAction) -> TextEditDone;
        4 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn add_gutter(TextEditGutterAt) -> TextEditGutterIndex;
        5 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn remove_gutter(TextEditGutter) -> TextEditDone;
        6 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn merge_gutters(TextEditLines) -> TextEditDone;
        7 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn clipboard(TextEditClipboard) -> TextEditDone;
    }
}

/// Provides `luna.ui.text_edit.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(text_edit_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, WRONG_PHASE};
    let node = |w: &Registry, e: Option<Entity>| {
        e.filter(|&e| w.contains(e) && w.get::<UiTextArea>(e).is_some())
    };
    macro_rules! input {
        ($t:ty) => {{
            let Ok(i) = call.input::<$t>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(e) = node(w, i.node) else {
                return NOT_FOUND;
            };
            (i, w, e)
        }};
    }
    match call.entry {
        0 => {
            let (i, w, e) = input!(TextEditSelect);
            let o = (i.origin_line as i64, i.origin_column as i64);
            let c = (i.caret_line as i64, i.caret_column as i64);
            let ok = text_edit(w, e, |t| {
                let valid = (0..t.caret_count() as i32).contains(&i.caret);
                if valid {
                    t.select(o, c, i.caret as usize);
                }
                valid
            });
            if ok != Some(true) {
                return INVALID;
            }
        }
        1 => {
            let (i, w, e) = input!(TextEditAddCaret);
            let added = text_edit(w, e, |t| t.add_caret(i.line as i64, i.column as i64));
            let index = added.flatten().map_or(-1, |i| i as i32);
            return call.output(&TextEditCaretIndex { index });
        }
        2 => {
            let (i, w, e) = input!(TextEditRange);
            let pos = |l: i32, c: i32| (l.max(0) as usize, c.max(0) as usize);
            let negative = [i.from_line, i.from_column, i.to_line, i.to_column]
                .iter()
                .any(|&v| v < 0);
            let (from, to) = (pos(i.from_line, i.from_column), pos(i.to_line, i.to_column));
            let done = text_edit(w, e, |t| t.remove_text(from, to));
            if negative || done.is_none_or(|r| r.is_err()) {
                return INVALID;
            }
        }
        4 => {
            let (i, w, e) = input!(TextEditGutterAt);
            let index = gutters::text_edit_add_gutter(w, e, i.at as i64).map_or(-1, |g| g as i32);
            return call.output(&TextEditGutterIndex { index });
        }
        5 => {
            let (i, w, e) = input!(TextEditGutter);
            if i.gutter < 0 || !gutters::text_edit_remove_gutter(w, e, i.gutter as usize) {
                return INVALID;
            }
        }
        6 => {
            let (i, w, e) = input!(TextEditLines);
            if i.from_line < 0 || i.to_line < 0 {
                return INVALID;
            }
            gutters::text_edit_merge_gutters(w, e, i.from_line as usize, i.to_line as usize);
        }
        7 => {
            let (i, w, e) = input!(TextEditClipboard);
            match i.op {
                CLIPBOARD_CUT => keys::cut(w, e, CAUSE_API),
                CLIPBOARD_COPY => keys::copy(w, e, CAUSE_API),
                CLIPBOARD_PASTE => keys::paste(w, e, CAUSE_API),
                CLIPBOARD_PASTE_PRIMARY => mouse::text_edit_paste_primary(w, e),
                _ => return INVALID,
            }
        }
        3 => {
            let (i, w, e) = input!(TextEditAction);
            if i.action > ACTION_CLEAR {
                return INVALID;
            }
            text_edit(w, e, |t| act(t, i.action));
            if matches!(i.action, ACTION_UNDO | ACTION_REDO) {
                // Godot's `undo` and `redo` bring the caret into view.
                view::adjust_viewport_to_caret(w, e, 0);
            }
        }
        _ => return INVALID,
    }
    call.output(&TextEditDone {})
}

/// Runs action `action` (`ACTION_*`).
fn act(t: &mut MultilineEdit, action: u32) {
    match action {
        ACTION_UNDO => t.undo(),
        ACTION_REDO => t.redo(),
        ACTION_CLEAR_UNDO_HISTORY => t.clear_undo_history(),
        ACTION_TAG_SAVED_VERSION => t.tag_saved_version(),
        ACTION_SELECT_ALL => t.select_all(),
        ACTION_DESELECT => t.deselect(None),
        ACTION_DELETE_SELECTION => t.delete_selection(None),
        ACTION_SELECT_WORD_UNDER_CARET => t.select_word_under_caret(None),
        ACTION_ADD_SELECTION_FOR_NEXT_OCCURRENCE => t.add_selection_for_next_occurrence(),
        ACTION_SKIP_SELECTION_FOR_NEXT_OCCURRENCE => t.skip_selection_for_next_occurrence(),
        ACTION_ADD_CARET_BELOW => t.add_caret_at_carets(true),
        ACTION_ADD_CARET_ABOVE => t.add_caret_at_carets(false),
        ACTION_REMOVE_SECONDARY_CARETS => t.remove_secondary_carets(),
        _ => t.clear(),
    }
}

/// One text edit's model, what `luna.ui` last wrote and saw, and the state of its view and
/// input.
#[derive(Default)]
pub(crate) struct Area {
    pub(crate) buffer: MultilineBuffer,
    cache: LineCache,
    text: Vec<u8>,
    carets: Vec<u8>,
    deselect_on_focus_loss: bool,
    /// The `luna-ui::line_gutters` and `luna-ui::line_backgrounds` bytes last seen.
    line_gutters: Vec<u8>,
    line_backgrounds: Vec<u8>,
    pub(crate) state: AreaState,
}

/// The view and input state of a text edit (module memory), handed to edits beside its buffer.
#[derive(Default)]
pub(crate) struct AreaState {
    pub(crate) view: view::ViewState,
    pub(crate) keys: keys::KeyState,
    pub(crate) mouse: mouse::MouseState,
    pub(crate) gutters: gutters::GutterState,
    /// When the caret blink last restarted (seconds).
    pub(crate) blink_reset: f64,
    /// The first line the minimap shows, kept after layout for drawing.
    pub(crate) minimap_first: usize,
    pub(crate) code: super::code_edit::CodeState,
}

/// The text edits' buffers and undo histories (module memory kept in the Registry, rebuilt from
/// the blobs when missing), and the coalesced events waiting for the end of the frame.
pub(crate) static AREAS: luna_app::Slot<UiTextAreas> = luna_app::Slot::new();

#[derive(Default)]
pub struct UiTextAreas {
    areas: HashMap<Entity, Area>,
    pending: Vec<(Entity, &'static str)>,
    events: Option<luna_ecs::EventCursor>,
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiTextArea>();
    registry.register_blob(CARETS_BLOB);
    registry.register_blob(WORD_SEPARATORS_BLOB);
    registry.register_blob(gutters::GUTTERS_BLOB);
    registry.register_blob(gutters::LINE_GUTTERS_BLOB);
    registry.register_blob(gutters::LINE_BACKGROUNDS_BLOB);
    registry.register_blob(SEARCH_TEXT_BLOB);
    registry.register_blob(HIGHLIGHTS_BLOB);
    registry.register::<draw::UiTextEditPaint>();
    super::code_edit::register(registry);
}

/// Defines the kind `text_edit` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "text_edit", "TextEdit") {
        let mouse = UiMouse {
            filter: MOUSE_STOP,
            cursor: CURSOR_IBEAM,
            ..UiMouse::default()
        };
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        registry.insert(
            e,
            (UiTextEdit::default(), UiTextArea::default(), mouse, focus),
        );
    }
    super::code_edit::define_kinds(registry);
}

fn carets_bytes(carets: &[Caret]) -> Vec<u8> {
    let mut out = Vec::with_capacity(carets.len() * 20);
    for c in carets {
        let fields = [c.line, c.column, c.origin_line, c.origin_column];
        for v in fields
            .into_iter()
            .map(|v| v as u32)
            .chain([c.selected as u32])
        {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// The carets a carets blob holds: line, column, origin line, origin column, selected.
fn carets_from(bytes: &[u8]) -> Vec<[i64; 5]> {
    let words: Vec<i64> = (bytes.as_chunks::<4>().0.iter())
        .map(|w| u32::from_le_bytes(*w) as i64)
        .collect();
    words.as_chunks::<5>().0.to_vec()
}

fn blob(registry: &mut Registry, e: Entity, name: &str) -> Vec<u8> {
    let id = registry.register_blob(name);
    registry.blob(e, id).unwrap_or_default().to_vec()
}

/// Runs `f` on `area` with `e`'s theme font measuring its lines, wrapped as its view says (one
/// unit per char, never wrapped, without the text cache).
pub(crate) fn run<R>(
    registry: &Registry,
    e: Entity,
    area: &mut Area,
    f: impl FnOnce(&mut MultilineEdit) -> R,
) -> R {
    measured(registry, e, area, |m, b, _| match m {
        Some(m) => f(&mut b.edit(m)),
        None => f(&mut b.edit(&mut ColumnMetrics as &mut dyn LineMetrics)),
    })
}

/// Runs `f` with `area`'s line metrics (`e`'s theme font, tabs and wrap; `None` without the
/// text cache), buffer and state.
fn measured<R>(
    registry: &Registry,
    e: Entity,
    area: &mut Area,
    f: impl FnOnce(Option<&mut ShapedMetrics>, &mut MultilineBuffer, &mut AreaState) -> R,
) -> R {
    let tab = area.buffer.tab_size();
    let Area {
        buffer,
        cache,
        state,
        ..
    } = area;
    match text::theme_font(registry, e) {
        Some((t, font, size)) => {
            let db = t.db();
            let style = TextStyle::new(font, size);
            let wrap = view::wrap(registry, e);
            let mut m = ShapedMetrics::new(db, style, tab, cache).wrapped(wrap);
            f(Some(&mut m), buffer, state)
        }
        None => f(None, buffer, state),
    }
}

/// Runs `f` on text edit `e`'s line metrics, buffer and state (see [`measured`]) without
/// reporting anything; `None` if `e` is no text edit.
pub(crate) fn with_area<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(Option<&mut ShapedMetrics>, &mut MultilineBuffer, &mut AreaState) -> R,
) -> Option<R> {
    let mut area = load(registry, e)?;
    let r = measured(registry, e, &mut area, f);
    let happened = area.buffer.take_events();
    gutters::follow_lines(&mut area.state.gutters, &happened);
    store(registry, e, area);
    report(registry, e, happened, CAUSE_API);
    Some(r)
}

/// Reads text edit `e`'s state; `None` if it has none yet.
pub(crate) fn state<R>(
    registry: &Registry,
    e: Entity,
    f: impl FnOnce(&AreaState) -> R,
) -> Option<R> {
    let areas = AREAS.read(registry)?;
    areas.areas.get(&e).map(|a| f(&a.state))
}

/// Reads text edit `e`'s buffer and state as last stored; `None` if it has none yet.
pub(crate) fn peek<R>(
    registry: &Registry,
    e: Entity,
    f: impl FnOnce(&MultilineBuffer, &AreaState) -> R,
) -> Option<R> {
    let areas = AREAS.read(registry)?;
    areas.areas.get(&e).map(|a| f(&a.buffer, &a.state))
}

/// Text edit `e`'s model as last stored, without syncing it; `None` if it has none yet.
pub(crate) fn area_mut<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut Area) -> R,
) -> Option<R> {
    let mut areas = AREAS.write(registry)?;
    areas.areas.get_mut(&e).map(f)
}

/// Text edit `e`'s model, in step with its components and blobs (applied silently).
fn load(registry: &mut Registry, e: Entity) -> Option<Area> {
    let (&te, &ta) = (
        registry.get::<UiTextEdit>(e)?,
        registry.get::<UiTextArea>(e)?,
    );
    let mut areas = AREAS.take(registry).unwrap_or_default();
    let mut area = areas.areas.remove(&e).unwrap_or_else(|| Area {
        deselect_on_focus_loss: te.deselect_on_focus_loss,
        ..Area::default()
    });
    AREAS.put(registry, areas);
    let (text, carets) = (blob(registry, e, TEXT_BLOB), blob(registry, e, CARETS_BLOB));
    let separators = blob(registry, e, WORD_SEPARATORS_BLOB);
    let cells = blob(registry, e, gutters::LINE_GUTTERS_BLOB);
    if cells != area.line_gutters {
        area.state.gutters.cells = gutters::cells_from(&cells);
        area.line_gutters = cells;
    }
    let backgrounds = blob(registry, e, gutters::LINE_BACKGROUNDS_BLOB);
    if backgrounds != area.line_backgrounds {
        area.state.gutters.backgrounds = gutters::backgrounds_from(&backgrounds);
        area.line_backgrounds = backgrounds;
    }
    let b = &mut area.buffer;
    b.editable = te.editable;
    b.mid_grapheme = te.caret_mid_grapheme;
    b.backspace_composite = te.backspace_composite;
    b.selection_mode = match ta.selection_mode {
        SELECTION_MODE_SHIFT => SelectionMode::Shift,
        SELECTION_MODE_POINTER => SelectionMode::Pointer,
        SELECTION_MODE_WORD => SelectionMode::Word,
        SELECTION_MODE_LINE => SelectionMode::Line,
        _ => SelectionMode::None,
    };
    let tab = super::code_edit::tab_size(registry, e).unwrap_or(ta.tab_size);
    let _ = b.set_tab_size(if tab == 0 { 4 } else { tab as usize });
    let custom = String::from_utf8_lossy(&separators);
    let custom = ta.use_custom_word_separators.then_some(custom.as_ref());
    b.set_word_separators(ta.use_default_word_separators, custom);
    let focused = registry
        .get::<UiState>(e)
        .is_some_and(|s| s.flags & STATE_FOCUSED != 0);
    let deselect = te.deselect_on_focus_loss && !area.deselect_on_focus_loss && !focused;
    area.deselect_on_focus_loss = te.deselect_on_focus_loss;
    run(registry, e, &mut area, |t| {
        t.set_selecting_enabled(te.selecting);
        t.set_multiple_carets_enabled(ta.caret_multiple);
        if deselect {
            // Turning it on while unfocused drops the selection, as Godot's setter.
            t.deselect(None);
        }
    });
    if text != area.text {
        let s = String::from_utf8_lossy(&text).into_owned();
        run(registry, e, &mut area, |t| t.set_text(&s));
    }
    if carets != area.carets {
        let wanted = carets_from(&carets);
        run(registry, e, &mut area, |t| {
            t.remove_secondary_carets();
            for (i, &[line, column, origin_line, origin_column, selected]) in
                wanted.iter().enumerate()
            {
                let (caret, origin) = ((line, column), (origin_line, origin_column));
                let index = if i == 0 {
                    Some(0)
                } else {
                    t.add_caret(caret.0, caret.1)
                };
                if let Some(index) = index {
                    t.deselect(Some(index));
                    t.set_caret_line(caret.0, -1, index);
                    t.set_caret_column(caret.1, index);
                    if selected != 0 {
                        t.select(origin, caret, index);
                    }
                }
            }
            t.merge_overlapping_carets();
        });
    }
    super::code_edit::load(registry, e, &mut area);
    // Raw writes emit nothing.
    let raw = area.buffer.take_events();
    gutters::follow_lines(&mut area.state.gutters, &raw);
    Some(area)
}

/// Writes `area` back: the blobs and `UiTextArea`'s outputs.
fn store(registry: &mut Registry, e: Entity, mut area: Area) {
    let b = &area.buffer;
    area.text = b.text().into_bytes();
    area.carets = carets_bytes(b.carets());
    area.line_gutters = gutters::cells_bytes(&area.state.gutters.cells);
    area.line_backgrounds = gutters::backgrounds_bytes(&area.state.gutters.backgrounds);
    for (name, bytes) in [
        (TEXT_BLOB, &area.text),
        (CARETS_BLOB, &area.carets),
        (gutters::LINE_GUTTERS_BLOB, &area.line_gutters),
        (gutters::LINE_BACKGROUNDS_BLOB, &area.line_backgrounds),
    ] {
        let id = registry.register_blob(name);
        if registry.blob(e, id).unwrap_or_default() != bytes.as_slice() {
            registry.set_blob(e, id, bytes.clone());
        }
    }
    if let Some(&ta) = registry.get::<UiTextArea>(e) {
        let new = UiTextArea {
            version: b.version(),
            saved_version: b.saved_version(),
            has_undo: b.has_undo(),
            has_redo: b.has_redo(),
            selection_mode: b.selection_mode as u8,
            ..ta
        };
        if new != ta {
            registry.insert(e, (new,));
        }
    }
    super::code_edit::store(registry, e, &mut area);
    let mut areas = AREAS.take(registry).unwrap_or_default();
    areas.areas.insert(e, area);
    AREAS.put(registry, areas);
}

/// Edits text edit `e` (Godot's TextEdit API on a `MultilineEdit`) and reports what the edit
/// did: `lines_edited_from` and `text_set` at once, `text_changed` and `caret_changed` at the
/// end of the frame, all with cause `api`. `None` if `e` is no text edit.
pub fn text_edit<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut MultilineEdit) -> R,
) -> Option<R> {
    edit_caused(registry, e, CAUSE_API, |t, _| f(t))
}

/// [`text_edit`] for input: the events carry `cause`, and `f` also gets the node's state.
pub(crate) fn edit_caused<R>(
    registry: &mut Registry,
    e: Entity,
    cause: u32,
    f: impl FnOnce(&mut MultilineEdit, &mut AreaState) -> R,
) -> Option<R> {
    let mut area = load(registry, e)?;
    let r = measured(registry, e, &mut area, |m, b, s| match m {
        Some(m) => f(&mut b.edit(m), s),
        None => f(&mut b.edit(&mut ColumnMetrics as &mut dyn LineMetrics), s),
    });
    let happened = area.buffer.take_events();
    if (happened.iter()).any(|ev| matches!(ev, TextEvent::LinesEdited(..))) {
        area.state.keys.last_edit = Some(now(registry));
    }
    if cause != CAUSE_API {
        // Input shows the caret again (Godot's `_reset_caret_blink_timer`).
        area.state.blink_reset = now(registry);
    }
    gutters::follow_lines(&mut area.state.gutters, &happened);
    store(registry, e, area);
    report(registry, e, happened, cause);
    Some(r)
}

/// Seconds since the app started.
pub(crate) fn now(registry: &Registry) -> f64 {
    registry
        .find_singleton(luna_ecs::CORE)
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

/// Text edit `e`'s model, to read (Godot's TextEdit getters). `None` if `e` is no text edit.
pub fn text_edit_buffer(registry: &mut Registry, e: Entity) -> Option<MultilineBuffer> {
    let area = load(registry, e)?;
    let b = area.buffer.clone();
    store(registry, e, area);
    Some(b)
}

fn report(registry: &mut Registry, e: Entity, happened: Vec<TextEvent>, cause: u32) {
    super::code_edit::follow(registry, e, &happened, cause);
    for ev in happened {
        match ev {
            TextEvent::LinesEdited(from, to) => {
                let mut r = event(registry, "lines_edited_from", cause, e);
                r.i = [from as i64, to as i64];
                emit(registry, r, &[]);
            }
            TextEvent::TextSet => {
                let r = event(registry, "text_set", cause, e);
                emit(registry, r, &[]);
            }
            TextEvent::TextChanged | TextEvent::CaretChanged => {
                let kind = if ev == TextEvent::TextChanged {
                    "text_changed"
                } else {
                    "caret_changed"
                };
                let mut areas = AREAS.take(registry).unwrap_or_default();
                if !areas.pending.contains(&(e, kind)) {
                    areas.pending.push((e, kind));
                }
                AREAS.put(registry, areas);
            }
            TextEvent::LineMovedDown(_) | TextEvent::LinesCleared => {}
        }
    }
}

/// Before layout: applies text and carets written from outside, and forgets text edits that
/// are gone.
pub(crate) fn sync(registry: &mut Registry) {
    let mut cursor = AREAS.write(registry).and_then(|mut a| a.events.take());
    mouse::react(registry, &mut cursor);
    match AREAS.write(registry) {
        Some(mut a) => a.events = cursor,
        None => {
            AREAS.put(
                registry,
                UiTextAreas {
                    events: cursor,
                    ..Default::default()
                },
            );
        }
    }
    // shortcut: every text edit is visited each frame; follow change logs when they are many.
    for (e, _) in all::<UiTextArea>(registry) {
        if registry.get::<UiNode>(e).is_some() {
            view::parts(registry, e);
            keys::tick(registry, e);
            view::tick(registry, e);
            mouse::tick(registry, e);
            super::code_edit::tick(registry, e);
            super::highlighter::tick(registry, e);
        }
        if let Some(area) = load(registry, e) {
            store(registry, e, area);
        }
    }
    let gone: Vec<Entity> = (AREAS.read(registry))
        .map(|a| a.areas.keys().copied().collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|&e| !registry.contains(e) || registry.get::<UiTextArea>(e).is_none())
        .collect();
    if let Some(mut areas) = AREAS.write(registry) {
        for e in gone {
            areas.areas.remove(&e);
        }
    }
}

/// At the end of the frame: queues the text edits' coalesced events.
pub(crate) fn flush(registry: &mut Registry, pending: &mut Pending) {
    let Some(mut areas) = AREAS.write(registry) else {
        return;
    };
    let queued = std::mem::take(&mut areas.pending);
    drop(areas);
    for (e, kind) in queued {
        pending.queue(registry, kind, CAUSE_API, e);
    }
}

/// The char index in the whole text (lines joined by `\n`) of (`line`, `column`).
fn char_index(text: &str, line: usize, column: usize) -> usize {
    let before: usize = text
        .split('\n')
        .take(line)
        .map(|l| l.chars().count() + 1)
        .sum();
    before + column
}

/// The (line, column) of char index `i` in the whole text, clamped to its end.
fn position_of(text: &str, mut i: usize) -> (i64, i64) {
    let lines: Vec<usize> = text.split('\n').map(|l| l.chars().count()).collect();
    for (l, &n) in lines.iter().enumerate() {
        if i <= n {
            return (l as i64, i as i64);
        }
        i -= n + 1;
    }
    let last = lines.len() - 1;
    (last as i64, lines[last] as i64)
}

/// Text edit `e`'s main caret for a screen reader: its selection origin and its position, as
/// char indices in the whole text.
pub(crate) fn a11y_selection(registry: &Registry, e: Entity) -> Option<(usize, usize)> {
    let text =
        String::from_utf8_lossy(registry.blob(e, registry.blob_id(TEXT_BLOB)?)?).into_owned();
    let carets = carets_from(registry.blob(e, registry.blob_id(CARETS_BLOB)?)?);
    let &[line, column, origin_line, origin_column, selected] = carets.first()?;
    let at = |l: i64, c: i64| char_index(&text, l as usize, c as usize);
    let focus = at(line, column);
    let anchor = if selected != 0 {
        at(origin_line, origin_column)
    } else {
        focus
    };
    Some((anchor, focus))
}

/// A screen reader's action on text edit `e`: `set_value` replaces the text, `replace_selected_text`
/// types `value` over the selections (both while editable), `set_text_selection` selects from
/// char index `xy[0]` to `xy[1]` with the main caret alone, `show_context_menu` opens its menu.
pub(crate) fn a11y_action(
    registry: &mut Registry,
    e: Entity,
    action: &str,
    value: &str,
    xy: [f32; 2],
    cause: u32,
) {
    let Some(&te) = registry.get::<UiTextEdit>(e) else {
        return;
    };
    match action {
        "set_value" if te.editable => {
            edit_caused(registry, e, cause, |t, _| {
                t.begin_complex_operation();
                t.select_all();
                t.delete_selection(None);
                t.insert_text_at_caret(value, None);
                t.end_complex_operation();
            });
        }
        "replace_selected_text" if te.editable => {
            edit_caused(registry, e, cause, |t, _| {
                t.insert_text_at_caret(value, None)
            });
        }
        "set_text_selection" => {
            let text = text::text(registry, e);
            let (from, to) = (
                position_of(&text, xy[0] as usize),
                position_of(&text, xy[1] as usize),
            );
            edit_caused(registry, e, cause, |t, _| {
                t.remove_secondary_carets();
                t.deselect(None);
                t.select(from, to, 0);
            });
        }
        "show_context_menu" => mouse::open_menu_at_caret(registry, e),
        _ => {}
    }
}

/// Focus left text edit `e`: its selection goes unless `deselect_on_focus_loss` is off.
pub(crate) fn focus_exited(registry: &mut Registry, e: Entity) {
    if registry
        .get::<UiTextEdit>(e)
        .is_some_and(|t| t.deselect_on_focus_loss)
        && registry.get::<UiTextArea>(e).is_some()
        && state(registry, e, |s| s.mouse.drag_attempt.is_none()).unwrap_or(true)
    {
        text_edit(registry, e, |t| t.deselect(None));
    }
}
