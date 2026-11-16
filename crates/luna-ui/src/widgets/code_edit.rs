//! Code edits (`code_edit`, Godot's CodeEdit): text edits that edit code.
//!
//! A code edit is a text edit whose node also has [`UiCodeEdit`]. Its buffer edits code
//! (`luna_text`'s delimiters, auto indent, auto brace completion, line folding and code
//! regions) with the options `UiCodeEdit` and the node's blobs give: string and comment
//! delimiters, brace pairs, auto indent prefixes and code region tags, each in Godot's property
//! form (Godot's defaults while a blob is missing). The lines folded away are the
//! `luna-ui::hidden_lines` blob, written back after every edit.
//!
//! `luna.ui` keeps three gutters on a code edit, found by name: `main_gutter` (breakpoints,
//! bookmarks and executing lines as the `MARKER_*` bits of each line's metadata, moving with
//! their lines), `line_numbers` and `fold_gutter`, drawn and sized as `UiCodeEdit` says. A
//! breakpoint that moves or goes with its line emits `breakpoint_toggled` (`i0` the line), as
//! does setting one.

use std::collections::BTreeSet;

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_text::{
    CodeOptions, DelimiterKind, MultilineBuffer, MultilineEdit, SelectionMode, TextEvent,
};

use super::label::GlyphDraw;
use super::line_edit::{CURSOR_IBEAM, UiTextEdit};
use super::text_edit::draw::{Shown, push_glyphs, shape_str, texture_size};
use super::text_edit::view::ShownRow;
use super::text_edit::{
    self, Area, GUTTER_CLICKABLE, GUTTER_DRAW, GUTTER_OVERWRITABLE, GUTTER_TYPE_CUSTOM, Gutter,
    UiTextArea, gutters, set_text_edit_line_gutter, text_edit_add_gutter, text_edit_line_gutter,
    text_edit_set_gutter,
};
use crate::draw::DrawList;
use crate::events::{CAUSE_API, emit, event};
use crate::style::{DATA_COLOR, DATA_ICON, value};
use crate::*;

/// Blob of a code edit's string delimiters (UTF-8): one per line, `start end`, or `start` alone
/// for one that runs to the line's end. Missing: Godot's `"` and `'`.
pub const STRING_DELIMITERS_BLOB: &str = "luna-ui::string_delimiters";
/// Blob of a code edit's comment delimiters, as [`STRING_DELIMITERS_BLOB`]. Missing: none.
pub const COMMENT_DELIMITERS_BLOB: &str = "luna-ui::comment_delimiters";
/// Blob of a code edit's auto brace completion pairs (UTF-8): one `open close` per line.
/// Missing: Godot's `()`, `{}`, `[]`, `""` and `''`.
pub const BRACE_PAIRS_BLOB: &str = "luna-ui::brace_pairs";
/// Blob of the chars after which a code edit's new line is indented once more (UTF-8).
/// Missing: `:{[(`.
pub const AUTO_INDENT_PREFIXES_BLOB: &str = "luna-ui::auto_indent_prefixes";
/// Blob of a code edit's code region tags (UTF-8): `start end`. Missing: `region endregion`.
pub const CODE_REGION_TAGS_BLOB: &str = "luna-ui::code_region_tags";
/// Blob of a code edit's hidden (folded away) lines: little-endian `u32` line indices, in order.
pub const HIDDEN_LINES_BLOB: &str = "luna-ui::hidden_lines";

const CONFIG: [&str; 5] = [
    STRING_DELIMITERS_BLOB,
    COMMENT_DELIMITERS_BLOB,
    BRACE_PAIRS_BLOB,
    AUTO_INDENT_PREFIXES_BLOB,
    CODE_REGION_TAGS_BLOB,
];

/// The names of a code edit's gutters.
pub const MAIN_GUTTER: &str = "main_gutter";
pub const LINE_NUMBERS_GUTTER: &str = "line_numbers";
pub const FOLD_GUTTER: &str = "fold_gutter";

/// Main gutter metadata bits (Godot's `MainGutterType`).
pub const MARKER_BREAKPOINT: i64 = 1;
pub const MARKER_BOOKMARK: i64 = 2;
pub const MARKER_EXECUTING: i64 = 4;

component! {
    /// A code edit's options (Godot's CodeEdit properties): columns per indent and tab
    /// (`indent_size`, 0 counts as 4), indents of spaces (`indent_use_spaces`), indenting a new
    /// line after an auto indent prefix (`auto_indent`), typing the close key of a brace pair
    /// after its open key (`auto_brace_completion`), folding lines (`line_folding`); and the
    /// gutters: breakpoints (also clickable), bookmarks (Shift-click) and executing lines in the
    /// main gutter, line numbers at least `line_numbers_min_digits` wide (padded with zeros
    /// while `zero_pad_line_numbers`), and the fold gutter.
    ///
    /// Assistance (`code_edit_assist`): completion on request (`code_completion`; `luna.ui`
    /// writes the option selected in its popup to `completion_selected`, -1 while closed), the
    /// code hint below the caret's line or above it (`code_hint_draw_below`), Ctrl over a
    /// symbol asking to validate it (`symbol_lookup_on_click`), and resting the pointer on one
    /// reporting it (`symbol_tooltip_on_hover`).
    pub struct UiCodeEdit {
        pub indent_size: u32,
        pub line_numbers_min_digits: i32,
        pub completion_selected: i32,
        pub indent_use_spaces: bool,
        pub auto_indent: bool,
        pub auto_brace_completion: bool,
        pub line_folding: bool,
        pub draw_breakpoints: bool,
        pub draw_bookmarks: bool,
        pub draw_executing_lines: bool,
        pub draw_line_numbers: bool,
        pub zero_pad_line_numbers: bool,
        pub draw_fold_gutter: bool,
        pub code_completion: bool,
        pub code_hint_draw_below: bool,
        pub symbol_lookup_on_click: bool,
        pub symbol_tooltip_on_hover: bool,
    }
}

impl Default for UiCodeEdit {
    fn default() -> Self {
        UiCodeEdit {
            indent_size: 4,
            line_numbers_min_digits: 3,
            completion_selected: -1,
            code_completion: false,
            code_hint_draw_below: true,
            symbol_lookup_on_click: false,
            symbol_tooltip_on_hover: false,
            indent_use_spaces: false,
            auto_indent: false,
            auto_brace_completion: false,
            line_folding: false,
            draw_breakpoints: false,
            draw_bookmarks: false,
            draw_executing_lines: false,
            draw_line_numbers: false,
            zero_pad_line_numbers: false,
            draw_fold_gutter: false,
        }
    }
}

component! {
    /// Input of `luna.ui.code_edit.v1` `set_marker`.
    #[derive(Default)]
    pub struct CodeEditMarker {
        pub node: Option<Entity>,
        pub line: i32,
        pub marker: u32,
        pub on: u32,
    }
}

component! {
    /// Input of `luna.ui.code_edit.v1` `clear_markers`.
    #[derive(Default)]
    pub struct CodeEditMarkers { pub node: Option<Entity>, pub marker: u32 }
}

component! {
    /// Input of `luna.ui.code_edit.v1` `fold`: `op` is a `FOLD_*` operation.
    #[derive(Default)]
    pub struct CodeEditFold { pub node: Option<Entity>, pub line: i32, pub op: u32 }
}

/// [`CodeEditFold`] operations.
pub const FOLD_LINE: u32 = 0;
pub const UNFOLD_LINE: u32 = 1;
pub const TOGGLE_LINE: u32 = 2;
pub const FOLD_ALL: u32 = 3;
pub const UNFOLD_ALL: u32 = 4;
pub const TOGGLE_AT_CARETS: u32 = 5;

component! {
    /// Input of `luna.ui.code_edit.v1` `edit`: `op` is an `EDIT_*` operation.
    #[derive(Default)]
    pub struct CodeEditOp { pub node: Option<Entity>, pub op: u32 }
}

/// [`CodeEditOp`] operations.
pub const EDIT_INDENT: u32 = 0;
pub const EDIT_INDENT_LINES: u32 = 1;
pub const EDIT_UNINDENT_LINES: u32 = 2;
pub const EDIT_CONVERT_INDENT: u32 = 3;
pub const EDIT_CREATE_CODE_REGION: u32 = 4;
pub const EDIT_DUPLICATE_SELECTION: u32 = 5;

component! {
    /// Input of `luna.ui.code_edit.v1` `query`.
    #[derive(Default)]
    pub struct CodeEditAt { pub node: Option<Entity>, pub line: i32, pub column: i32 }
}

component! {
    /// Output of `luna.ui.code_edit.v1` `query`: the string and comment delimiters around the
    /// position (-1 for none), where that region starts and ends (-1 when it does not), and
    /// the line's `LINE_*` flags.
    #[derive(Default)]
    pub struct CodeEditLineInfo {
        pub string: i32,
        pub comment: i32,
        pub start_line: i32,
        pub start_column: i32,
        pub end_line: i32,
        pub end_column: i32,
        pub flags: u32,
    }
}

/// [`CodeEditLineInfo`] flags.
pub const LINE_CAN_FOLD: u32 = 1;
pub const LINE_FOLDED: u32 = 2;
pub const LINE_HIDDEN: u32 = 4;
pub const LINE_REGION_START: u32 = 8;
pub const LINE_REGION_END: u32 = 16;

component! {
    /// Output of the `luna.ui.code_edit.v1` entries that return nothing.
    #[derive(Default)]
    pub struct CodeEditDone {}
}

/// `luna.ui.code_edit.v1` `lines` operations (a [`CodeEditOp`]'s `op`).
pub const LINES_MOVE_UP: u32 = 0;
pub const LINES_MOVE_DOWN: u32 = 1;
pub const LINES_DELETE: u32 = 2;
pub const LINES_DUPLICATE: u32 = 3;

component! {
    /// Input of `luna.ui.code_edit.v1` `completion`: `op` is a `COMPLETION_*` operation,
    /// `index` the option `COMPLETION_SELECT` selects.
    #[derive(Default)]
    pub struct CodeEditCompletion { pub node: Option<Entity>, pub op: u32, pub index: i32 }
}

/// [`CodeEditCompletion`] operations.
pub const COMPLETION_REQUEST: u32 = 0;
pub const COMPLETION_REQUEST_FORCED: u32 = 1;
pub const COMPLETION_CONFIRM: u32 = 2;
pub const COMPLETION_REPLACE: u32 = 3;
pub const COMPLETION_CANCEL: u32 = 4;
pub const COMPLETION_SELECT: u32 = 5;

luna_app::api! {
    /// Typed calls into `luna.ui.code_edit.v1`: line markers, folding, the indent and region
    /// edits, the delimiters and folds around a position, the line commands and completion.
    pub mod code_edit_api = "luna.ui.code_edit.v1", minor 1 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn set_marker(CodeEditMarker) -> CodeEditDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn clear_markers(CodeEditMarkers) -> CodeEditDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn fold(CodeEditFold) -> CodeEditDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn edit(CodeEditOp) -> CodeEditDone;
        4 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn query(CodeEditAt) -> CodeEditLineInfo;
        5 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn lines(CodeEditOp) -> CodeEditDone;
        6 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn completion(CodeEditCompletion) -> CodeEditDone;
    }
}

/// What `luna.ui` keeps per code edit: the option blobs and hidden lines last applied, the
/// breakpointed lines before the edit running, whether its gutters were made, and the digest
/// of what its highlighter last coloured.
#[derive(Default)]
pub(crate) struct CodeState {
    config: [Option<Vec<u8>>; 5],
    hidden: Vec<u8>,
    breakpoints: BTreeSet<usize>,
    made: bool,
    pub(crate) highlight: u64,
    pub(crate) assist: super::code_edit_assist::Assist,
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiCodeEdit>();
    for name in CONFIG.into_iter().chain([HIDDEN_LINES_BLOB]) {
        registry.register_blob(name);
    }
    super::highlighter::register(registry);
    super::code_edit_assist::register(registry);
}

/// Defines the kind `code_edit` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "code_edit", "CodeEdit") {
        let mouse = UiMouse {
            filter: MOUSE_STOP,
            cursor: CURSOR_IBEAM,
            ..UiMouse::default()
        };
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        let parts = (UiTextEdit::default(), UiTextArea::default());
        registry.insert(e, (parts.0, parts.1, UiCodeEdit::default(), mouse, focus));
    }
}

/// Provides `luna.ui.code_edit.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(code_edit_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, WRONG_PHASE};
    macro_rules! input {
        ($t:ty) => {{
            let Ok(i) = call.input::<$t>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(e) = i
                .node
                .filter(|&e| w.contains(e) && w.get::<UiCodeEdit>(e).is_some())
            else {
                return NOT_FOUND;
            };
            (i, w, e)
        }};
    }
    let all = MARKER_BREAKPOINT | MARKER_BOOKMARK | MARKER_EXECUTING;
    match call.entry {
        0 => {
            let (i, w, e) = input!(CodeEditMarker);
            let marker = i.marker as i64;
            if i.line < 0 || marker == 0 || marker & !all != 0 {
                return INVALID;
            }
            if !set_marker(w, e, i.line as usize, marker, i.on != 0, CAUSE_API) {
                return INVALID;
            }
        }
        1 => {
            let (i, w, e) = input!(CodeEditMarkers);
            if i.marker as i64 & !all != 0 {
                return INVALID;
            }
            code_edit_clear_markers(w, e, i.marker as i64);
        }
        2 => {
            let (i, w, e) = input!(CodeEditFold);
            let line = i.line.max(0) as usize;
            let lines = text_edit::text_edit(w, e, |t| t.line_count()).unwrap_or(0);
            let per_line = matches!(i.op, FOLD_LINE | UNFOLD_LINE | TOGGLE_LINE);
            if i.op > TOGGLE_AT_CARETS || (per_line && (i.line < 0 || line >= lines)) {
                return INVALID;
            }
            text_edit::text_edit(w, e, |t| match i.op {
                FOLD_LINE => {
                    t.fold_line(line);
                }
                UNFOLD_LINE => {
                    t.unfold_line(line);
                }
                TOGGLE_LINE => t.toggle_foldable_line(line),
                FOLD_ALL => t.fold_all_lines(),
                UNFOLD_ALL => t.unfold_all_lines(),
                _ => t.toggle_foldable_lines_at_carets(),
            });
        }
        3 => {
            let (i, w, e) = input!(CodeEditOp);
            if i.op > EDIT_DUPLICATE_SELECTION {
                return INVALID;
            }
            text_edit::text_edit(w, e, |t| match i.op {
                EDIT_INDENT => t.do_indent(),
                EDIT_INDENT_LINES => t.indent_lines(),
                EDIT_UNINDENT_LINES => t.unindent_lines(),
                EDIT_CONVERT_INDENT => {
                    let _ = t.convert_indent(None, None);
                }
                EDIT_CREATE_CODE_REGION => t.create_code_region(),
                _ => t.duplicate_selection(),
            });
        }
        4 => {
            let (i, w, e) = input!(CodeEditAt);
            let Some(b) = text_edit::text_edit_buffer(w, e) else {
                return NOT_FOUND;
            };
            let (l, c) = (i.line.max(0) as usize, i.column.max(0) as usize);
            if i.line < 0 || i.column < 0 || l >= b.line_count() || c > b.line_len(l) {
                return INVALID;
            }
            let idx = |d: Option<usize>| d.map_or(-1, |d| d as i32);
            let pos = |p: Option<(usize, usize)>| p.map_or((-1, -1), |(l, c)| (l as i32, c as i32));
            let (start_line, start_column) = pos(b.delimiter_start_position(l, c));
            let (end_line, end_column) = pos(b.delimiter_end_position(l, c));
            let flags = [
                (b.can_fold_line(l), LINE_CAN_FOLD),
                (b.is_line_folded(l), LINE_FOLDED),
                (b.is_line_hidden(l), LINE_HIDDEN),
                (b.is_line_code_region_start(l), LINE_REGION_START),
                (b.is_line_code_region_end(l), LINE_REGION_END),
            ];
            return call.output(&CodeEditLineInfo {
                string: idx(b.is_in_string(l, Some(c))),
                comment: idx(b.is_in_comment(l, Some(c))),
                start_line,
                start_column,
                end_line,
                end_column,
                flags: (flags.iter()).filter(|f| f.0).map(|f| f.1).sum(),
            });
        }
        5 => {
            let (i, w, e) = input!(CodeEditOp);
            if i.op > LINES_DUPLICATE {
                return INVALID;
            }
            text_edit::text_edit(w, e, |t| match i.op {
                LINES_MOVE_UP => t.move_lines_up(),
                LINES_MOVE_DOWN => t.move_lines_down(),
                LINES_DELETE => t.delete_lines(),
                _ => t.duplicate_lines(),
            });
            text_edit::view::adjust_viewport_to_caret(w, e, 0);
        }
        6 => {
            use super::code_edit_assist as assist;
            let (i, w, e) = input!(CodeEditCompletion);
            match i.op {
                COMPLETION_REQUEST => assist::request(w, e, false, CAUSE_API),
                COMPLETION_REQUEST_FORCED => assist::request(w, e, true, CAUSE_API),
                COMPLETION_CONFIRM => assist::confirm(w, e, false, CAUSE_API),
                COMPLETION_REPLACE => assist::confirm(w, e, true, CAUSE_API),
                COMPLETION_CANCEL => assist::cancel(w, e),
                COMPLETION_SELECT if i.index >= 0 && assist::select(w, e, i.index as usize) => {}
                _ => return INVALID,
            }
        }
        _ => return INVALID,
    }
    call.output(&CodeEditDone {})
}

fn blob(registry: &Registry, e: Entity, name: &str) -> Option<Vec<u8>> {
    registry
        .blob_id(name)
        .and_then(|id| registry.blob(e, id))
        .map(<[u8]>::to_vec)
}

/// The tab size of code edit `e` (its indent size); `None` if it is no code edit.
pub(crate) fn tab_size(registry: &Registry, e: Entity) -> Option<u32> {
    registry.get::<UiCodeEdit>(e).map(|c| c.indent_size)
}

/// Brings text edit `e`'s buffer in step with its code editing options and blobs (or turns code
/// editing off without `UiCodeEdit`), and notes its breakpointed lines.
pub(crate) fn load(registry: &Registry, e: Entity, area: &mut Area) {
    let Some(&ce) = registry.get::<UiCodeEdit>(e) else {
        if area.buffer.is_code_editing() {
            text_edit::run(registry, e, area, |t| t.set_code_editing(false));
            area.state.code = CodeState::default();
        }
        return;
    };
    let config = CONFIG.map(|n| blob(registry, e, n));
    let hidden = blob(registry, e, HIDDEN_LINES_BLOB).unwrap_or_default();
    let seen = &area.state.code;
    let changed: [bool; 5] = std::array::from_fn(|i| config[i] != seen.config[i]);
    let refold = hidden != seen.hidden;
    text_edit::run(registry, e, area, |t| {
        t.set_code_editing(true);
        let o = CodeOptions {
            indent_size: if ce.indent_size == 0 {
                4
            } else {
                ce.indent_size as usize
            },
            indent_using_spaces: ce.indent_use_spaces,
            auto_indent: ce.auto_indent,
            auto_brace_completion: ce.auto_brace_completion,
        };
        if o != t.code_options() {
            let _ = t.set_code_options(o);
        }
        if t.is_line_folding_enabled() != ce.line_folding {
            t.set_line_folding(ce.line_folding);
        }
        let text = |i: usize| {
            config[i]
                .as_deref()
                .map(|b| String::from_utf8_lossy(b).into_owned())
        };
        for (i, kind, default) in [
            (0, DelimiterKind::String, "\" \"\n' '"),
            (1, DelimiterKind::Comment, ""),
        ] {
            if changed[i] {
                let keys = text(i).unwrap_or_else(|| default.into());
                t.set_delimiters(kind, &keys.lines().collect::<Vec<_>>());
            }
        }
        if changed[2] {
            let pairs = text(2).unwrap_or_else(|| "( )\n{ }\n[ ]\n\" \"\n' '".into());
            let pairs: Vec<(&str, &str)> =
                (pairs.lines()).filter_map(|l| l.split_once(' ')).collect();
            t.set_brace_pairs(&pairs);
        }
        if changed[3] {
            let chars = text(3).unwrap_or_else(|| ":{[(".into());
            let chars: Vec<String> = chars.chars().map(String::from).collect();
            t.set_auto_indent_prefixes(&chars.iter().map(String::as_str).collect::<Vec<_>>());
        }
        if changed[4] {
            let tags = text(4).unwrap_or_else(|| "region endregion".into());
            if let Some((start, end)) = tags.trim().split_once(' ') {
                let _ = t.set_code_region_tags(start, end.trim());
            }
        }
        if refold {
            let lines: Vec<usize> = (hidden.as_chunks::<4>().0.iter())
                .map(|w| u32::from_le_bytes(*w) as usize)
                .collect();
            t.set_hidden_lines(&lines);
        }
    });
    let main = gutter_index(registry, e, MAIN_GUTTER);
    let code = &mut area.state.code;
    (code.config, code.hidden) = (config, hidden);
    code.breakpoints = main.map_or_else(BTreeSet::new, |g| {
        marked(&area.state.gutters.cells, g, MARKER_BREAKPOINT)
    });
}

/// Writes code edit `e`'s hidden lines back.
pub(crate) fn store(registry: &mut Registry, e: Entity, area: &mut Area) {
    if !area.buffer.is_code_editing() {
        return;
    }
    let bytes: Vec<u8> = (area.buffer.hidden_lines().iter())
        .flat_map(|&l| (l as u32).to_le_bytes())
        .collect();
    let id = registry.register_blob(HIDDEN_LINES_BLOB);
    let now = registry.blob(e, id);
    if now.unwrap_or_default() != bytes.as_slice() && !(now.is_none() && bytes.is_empty()) {
        registry.set_blob(e, id, bytes.clone());
    }
    area.state.code.hidden = bytes;
}

/// The lines of `cells` whose gutter `g` metadata has bits `marker`.
fn marked(cells: &[Vec<text_edit::GutterCell>], g: usize, marker: i64) -> BTreeSet<usize> {
    (cells.iter().enumerate())
        .filter(|(_, c)| c.get(g).is_some_and(|c| c.metadata & marker != 0))
        .map(|(l, _)| l)
        .collect()
}

/// The index of text edit `e`'s gutter named `name`.
fn gutter_index(registry: &Registry, e: Entity, name: &str) -> Option<usize> {
    (gutters(registry, e).iter()).position(|g| registry.symbol_name(Symbol(g.name)) == Some(name))
}

/// After an edit of code edit `e` (Godot's `_text_changed` bookkeeping): a breakpoint whose
/// line went or moved emits `breakpoint_toggled` for its old line and, where it went to a line
/// the edit's line count change away that is breakpointed, for that line too.
pub(crate) fn follow(registry: &mut Registry, e: Entity, happened: &[TextEvent], cause: u32) {
    if registry.get::<UiCodeEdit>(e).is_none() {
        return;
    }
    let (mut from, mut changed) = (None::<usize>, 0i64);
    for ev in happened {
        match *ev {
            TextEvent::LinesEdited(a, b) if a != b => {
                changed += b as i64 - a as i64;
                from = Some(from.map_or(a.min(b), |f| f.min(a.min(b))));
            }
            TextEvent::TextSet => from = Some(0),
            _ => {}
        }
    }
    let (Some(from), Some(main)) = (from, gutter_index(registry, e, MAIN_GUTTER)) else {
        return;
    };
    let Some((before, now, lines)) = text_edit::area_mut(registry, e, |a| {
        let now = marked(&a.state.gutters.cells, main, MARKER_BREAKPOINT);
        (a.state.code.breakpoints.clone(), now, a.buffer.line_count())
    }) else {
        return;
    };
    let mut toggled = Vec::new();
    for line in before {
        if line < from || (line < lines && now.contains(&line)) {
            continue;
        }
        toggled.push(line);
        let next = line as i64 + changed;
        if next > -1 && (next as usize) < lines && now.contains(&(next as usize)) {
            toggled.push(next as usize);
        }
    }
    text_edit::area_mut(registry, e, |a| a.state.code.breakpoints = now);
    for line in toggled {
        let mut ev = event(registry, "breakpoint_toggled", cause, e);
        ev.i = [line as i64, 0];
        emit(registry, ev, &[]);
    }
}

/// Godot's CodeEdit gutters on code edit `e`, made once in front of any others.
fn ensure_gutters(registry: &mut Registry, e: Entity) {
    let made = text_edit::state(registry, e, |s| s.code.made).unwrap_or(false);
    let named = [MAIN_GUTTER, LINE_NUMBERS_GUTTER, FOLD_GUTTER]
        .iter()
        .any(|n| gutter_index(registry, e, n).is_some());
    if !made && !named {
        for (i, name) in [MAIN_GUTTER, LINE_NUMBERS_GUTTER, FOLD_GUTTER]
            .iter()
            .enumerate()
        {
            text_edit_add_gutter(registry, e, i as i64);
            let name = registry.intern(name).0;
            let overwritable = if i == 0 { GUTTER_OVERWRITABLE } else { 0 };
            text_edit_set_gutter(registry, e, i, |g| {
                *g = Gutter {
                    name,
                    kind: GUTTER_TYPE_CUSTOM,
                    width: g.width,
                    flags: overwritable,
                }
            });
        }
    }
    if !made {
        text_edit::area_mut(registry, e, |a| a.state.code.made = true);
    }
}

/// Godot's `line_number_digits`: at least `min` digits, as many as the last line number has.
fn digits(min: i32, lines: usize) -> usize {
    (min.max(0) as usize).max(lines.max(1).ilog10() as usize + 1)
}

/// Each frame: makes code edit `e`'s gutters, then draws, sizes and makes them clickable as
/// `UiCodeEdit` says (Godot's gutter setters and `_update_line_number_gutter_width`).
pub(crate) fn tick(registry: &mut Registry, e: Entity) {
    let Some(&ce) = registry.get::<UiCodeEdit>(e) else {
        return;
    };
    ensure_gutters(registry, e);
    let lh = text_edit::text_edit_line_height(registry, e);
    let zero = text::string_size(registry, e, "0").map_or(0.0, |s| s[0]);
    let lines = text_edit::area_mut(registry, e, |a| a.buffer.line_count()).unwrap_or(1);
    let numbers = (digits(ce.line_numbers_min_digits, lines) + 1) as f32 * zero;
    let draw = |on: bool| if on { GUTTER_DRAW } else { 0 };
    let main_drawn = ce.draw_breakpoints || ce.draw_bookmarks || ce.draw_executing_lines;
    let main_click = if ce.draw_breakpoints {
        GUTTER_CLICKABLE
    } else {
        0
    };
    for (name, flags, width) in [
        (MAIN_GUTTER, draw(main_drawn) | main_click, lh as i32),
        (
            LINE_NUMBERS_GUTTER,
            draw(ce.draw_line_numbers),
            numbers as i32,
        ),
        (FOLD_GUTTER, draw(ce.draw_fold_gutter), (lh / 1.2) as i32),
    ] {
        let Some(i) = gutter_index(registry, e, name) else {
            continue;
        };
        let g = gutters(registry, e)[i];
        let flags = (g.flags & !(GUTTER_DRAW | GUTTER_CLICKABLE)) | flags;
        if (g.flags, g.width) != (flags, width) {
            text_edit_set_gutter(registry, e, i, |g| (g.flags, g.width) = (flags, width));
        }
    }
    super::code_edit_assist::tick(registry, e);
}

/// Godot's `set_line_as_breakpoint` and its bookmark and executing line twins: turns bits
/// `marker` of line `line` on or off; setting a breakpoint emits `breakpoint_toggled` with
/// `cause`. False (and nothing) past the last line.
fn set_marker(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    marker: i64,
    on: bool,
    cause: u32,
) -> bool {
    ensure_gutters(registry, e);
    let Some(main) = gutter_index(registry, e, MAIN_GUTTER) else {
        return false;
    };
    let set = |c: &mut text_edit::GutterCell| {
        c.metadata = if on {
            c.metadata | marker
        } else {
            c.metadata & !marker
        }
    };
    if !set_text_edit_line_gutter(registry, e, line, main, set) {
        return false;
    }
    if marker & MARKER_BREAKPOINT != 0 {
        text_edit::area_mut(registry, e, |a| {
            let b = &mut a.state.code.breakpoints;
            if on { b.insert(line) } else { b.remove(&line) }
        });
        let mut ev = event(registry, "breakpoint_toggled", cause, e);
        ev.i = [line as i64, 0];
        emit(registry, ev, &[]);
    }
    true
}

/// Turns the `MARKER_*` bits `marker` of line `line` of code edit `e` on or off (Godot's
/// `set_line_as_breakpoint`, `set_line_as_bookmarked`, `set_line_as_executing`); a breakpoint
/// emits `breakpoint_toggled`. False (and nothing) if `e` is no code edit or past the last line.
pub fn code_edit_set_line_marker(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    marker: i64,
    on: bool,
) -> bool {
    registry.get::<UiCodeEdit>(e).is_some() && set_marker(registry, e, line, marker, on, CAUSE_API)
}

/// The `MARKER_*` bits line `line` of code edit `e` has.
pub fn code_edit_line_markers(registry: &Registry, e: Entity, line: usize) -> i64 {
    gutter_index(registry, e, MAIN_GUTTER)
        .map_or(0, |g| text_edit_line_gutter(registry, e, line, g).metadata)
}

/// The lines of code edit `e` with any of the `MARKER_*` bits `marker`, top to bottom (Godot's
/// `get_breakpointed_lines` and its twins).
pub fn code_edit_marked_lines(registry: &Registry, e: Entity, marker: i64) -> Vec<usize> {
    let Some(g) = gutter_index(registry, e, MAIN_GUTTER) else {
        return vec![];
    };
    let bytes = blob(registry, e, text_edit::LINE_GUTTERS_BLOB).unwrap_or_default();
    marked(&text_edit::gutters::cells_from(&bytes), g, marker)
        .into_iter()
        .collect()
}

/// Turns the `MARKER_*` bits `marker` off on every line of code edit `e` (Godot's
/// `clear_breakpointed_lines` and its twins); each breakpoint emits `breakpoint_toggled`.
pub fn code_edit_clear_markers(registry: &mut Registry, e: Entity, marker: i64) {
    for bit in [MARKER_BREAKPOINT, MARKER_BOOKMARK, MARKER_EXECUTING] {
        if marker & bit != 0 {
            for line in code_edit_marked_lines(registry, e, bit) {
                code_edit_set_line_marker(registry, e, line, bit, false);
            }
        }
    }
}

/// A click on gutter `gutter` of line `line` of text edit `e` (Godot's CodeEdit
/// `_gutter_clicked`): the main gutter toggles a breakpoint (a bookmark with Shift), the line
/// numbers select the line, the fold gutter folds or unfolds it.
pub(crate) fn gutter_clicked(
    registry: &mut Registry,
    e: Entity,
    line: usize,
    gutter: usize,
    shift: bool,
    cause: u32,
) {
    let Some(&ce) = registry.get::<UiCodeEdit>(e) else {
        return;
    };
    let is = |registry: &Registry, name: &str| gutter_index(registry, e, name) == Some(gutter);
    if is(registry, MAIN_GUTTER) {
        let marker = match shift {
            false if ce.draw_breakpoints => MARKER_BREAKPOINT,
            true if ce.draw_bookmarks => MARKER_BOOKMARK,
            _ => return,
        };
        let on = code_edit_line_markers(registry, e, line) & marker == 0;
        set_marker(registry, e, line, marker, on, cause);
    } else if is(registry, LINE_NUMBERS_GUTTER) {
        text_edit::edit_caused(registry, e, cause, |t, _| {
            t.remove_secondary_carets();
            t.set_selection_mode(SelectionMode::Line);
            let l = line as i64;
            if line + 1 == t.line_count() {
                t.select((l, 0), (l, i64::MAX), 0);
            } else {
                t.select((l, 0), (l + 1, 0), 0);
            }
        });
    } else if is(registry, FOLD_GUTTER) {
        text_edit::edit_caused(registry, e, cause, |t, _| {
            if t.is_line_folded(line) {
                t.unfold_line(line);
            } else if t.can_fold_line(line) {
                t.fold_line(line);
            }
        });
    }
}

/// The edit a code edit makes of a key instead of its text edit's (Godot's CodeEdit
/// `gui_input`): `ui_text_indent` indents, `ui_text_dedent` unindents.
pub(crate) fn key_edit(
    registry: &mut Registry,
    e: Entity,
    is: &dyn Fn(&mut Registry, &str) -> bool,
) -> Option<fn(&mut MultilineEdit)> {
    registry.get::<UiCodeEdit>(e)?;
    if is(registry, "ui_text_indent") {
        Some(|t| t.do_indent())
    } else if is(registry, "ui_text_dedent") {
        Some(|t| t.unindent_lines())
    } else {
        None
    }
}

/// What code edit `e` draws that its text edit's digest does not cover.
pub(crate) fn paint_key(registry: &Registry, e: Entity) -> String {
    use super::code_edit_assist::{GUIDELINES_BLOB, LOOKUP_WORD_BLOB};
    let hidden = blob(registry, e, HIDDEN_LINES_BLOB);
    let assist = (
        blob(registry, e, GUIDELINES_BLOB),
        blob(registry, e, LOOKUP_WORD_BLOB),
    );
    format!("{:?}{hidden:?}{assist:?}", registry.get::<UiCodeEdit>(e))
}

fn color(registry: &Registry, e: Entity, name: &str) -> [f32; 4] {
    value(registry, e, DATA_COLOR, name).color()
}

fn icon(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    value(registry, e, DATA_ICON, name).entity()
}

/// Under the text of line `line` of code edit `e`: a folded code region's background (Godot
/// sets it as the line's background colour while folded).
pub(crate) fn draw_line_background(
    registry: &Registry,
    e: Entity,
    b: &MultilineBuffer,
    line: usize,
    rect: [f32; 4],
    out: &mut DrawList,
) {
    if registry.get::<UiCodeEdit>(e).is_some()
        && b.is_line_code_region_start(line)
        && b.is_line_folded(line)
    {
        out.rect(
            rect,
            color(registry, e, "folded_code_region_color"),
            true,
            -1.0,
            false,
        );
    }
}

/// The folded line mark after the last row `r` of a folded line of code edit `e`, drawn while
/// its middle is between `[beg, end]` of a row `rh` high (Godot's `folded_eol_icon`).
pub(crate) fn draw_folded_end(
    registry: &Registry,
    e: Entity,
    b: &MultilineBuffer,
    r: &ShownRow,
    [beg, end, rh]: [f32; 3],
    out: &mut DrawList,
) {
    if registry.get::<UiCodeEdit>(e).is_none() || !b.is_line_folded(r.line) {
        return;
    }
    let Some(i) = icon(registry, e, "folded_eol_icon") else {
        return;
    };
    let Some([w, h]) = texture_size(registry, i) else {
        return;
    };
    let x = r.x + r.text.width + (w / 2.0).trunc();
    if x >= beg && x < end {
        let mut tint = color(registry, e, "code_folding_color");
        tint[3] = 1.0;
        out.texture(i, [x, r.y + ((rh - h) / 2.0).trunc()], tint);
    }
}

/// A custom gutter `gutter` (index `g`) of line `line` of code edit `e` in `region`: the main
/// gutter's markers and the fold gutter's icons (Godot's draw callbacks).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_gutter(
    registry: &Registry,
    e: Entity,
    s: &Shown,
    gutter: Gutter,
    g: usize,
    line: usize,
    [x, y, w, h]: [f32; 4],
    out: &mut DrawList,
) {
    let Some(&ce) = registry.get::<UiCodeEdit>(e) else {
        return;
    };
    let mut draw = |name: &str, rect: [f32; 4], tint: [f32; 4]| {
        if let Some(i) = icon(registry, e, name) {
            out.texture_rect(i, rect, false, tint, false);
        }
    };
    match registry.symbol_name(Symbol(gutter.name)) {
        Some(MAIN_GUTTER) => {
            let m = (s.cells.get(line).and_then(|c| c.get(g))).map_or(0, |c| c.metadata);
            if ce.draw_breakpoints && m & MARKER_BREAKPOINT != 0 {
                let p = (w / 6.0).trunc();
                let rect = [x + p, y + p, w - 2.0 * p, h - 2.0 * p];
                draw("breakpoint", rect, color(registry, e, "breakpoint_color"));
            }
            if ce.draw_bookmarks && m & MARKER_BOOKMARK != 0 {
                let (hp, vp) = ((w / 2.0).trunc(), (h / 4.0).trunc());
                let rect = [x + hp, y, w - hp * 1.1, h - vp];
                draw("bookmark", rect, color(registry, e, "bookmark_color"));
            }
            if ce.draw_executing_lines && m & MARKER_EXECUTING != 0 {
                let (hp, vp) = ((w / 10.0).trunc(), (h / 4.0).trunc());
                let rect = [x + hp, y + vp, w - 2.0 * hp, h - 2.0 * vp];
                draw(
                    "executing_line",
                    rect,
                    color(registry, e, "executing_line_color"),
                );
            }
        }
        Some(FOLD_GUTTER) => {
            let b = &s.b;
            let can_fold = b.can_fold_line(line);
            if !can_fold && !b.is_line_folded(line) {
                return;
            }
            let (hp, vp) = ((w / 10.0).trunc(), (h / 6.0).trunc());
            let rect = [x + hp, y + vp, w - 2.0 * hp, h - 2.0 * vp];
            if b.is_line_code_region_start(line) {
                let mut tint = color(registry, e, "folded_code_region_color");
                tint[3] = tint[3].max(0.4);
                let name = if can_fold {
                    "can_fold_code_region"
                } else {
                    "folded_code_region"
                };
                draw(name, rect, tint);
            } else {
                let name = if can_fold { "can_fold" } else { "folded" };
                draw(name, rect, color(registry, e, "code_folding_color"));
            }
        }
        _ => {}
    }
}

/// The glyphs of custom gutter `gutter` (index `g`) of line `line` of code edit `te` in
/// `region`: its line number, in the cell's colour unless that is white (Godot's
/// `_line_number_draw_callback`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn gutter_glyphs(
    registry: &Registry,
    te: Entity,
    s: &Shown,
    gutter: Gutter,
    g: usize,
    line: usize,
    [x, y, w, h]: [f32; 4],
    out: &mut Vec<GlyphDraw>,
) {
    let Some(&ce) = registry.get::<UiCodeEdit>(te) else {
        return;
    };
    if registry.symbol_name(Symbol(gutter.name)) != Some(LINE_NUMBERS_GUTTER) {
        return;
    }
    let n = digits(ce.line_numbers_min_digits, s.b.line_count());
    let number = if ce.zero_pad_line_numbers {
        format!("{:0>n$}", line + 1)
    } else {
        format!("{:>n$}", line + 1)
    };
    let Some(t) = shape_str(registry, te, &number) else {
        return;
    };
    let rtl = registry
        .get::<UiGlobal>(te)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
    let at_x = if rtl { x + w - t.width } else { x };
    let at_y = y + h / 2.0 - (t.ascent + t.descent) / 2.0 + t.ascent;
    let cell = s.cells.get(line).and_then(|c| c.get(g));
    let mut c = cell.map_or([1.0; 4], |c| c.color);
    if c == [1.0; 4] {
        c = color(registry, te, "line_number_color");
    }
    push_glyphs(out, &t, [at_x, at_y], |_, _| Some(c));
}
