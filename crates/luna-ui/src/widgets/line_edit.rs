//! Line edits (`line_edit`, Godot's LineEdit): single-line text fields.
//!
//! The text is the node's `luna-ui::text` blob; the caret, selection and edit mode are written
//! into [`UiTextEdit`]. Edits run on a `luna_text::TextBuffer` kept per node in the Registry
//! resource [`UiTextFields`] with the undo history and the IME composition; a text blob written
//! from outside replaces the text as Godot's `set_text` (caret at the start, no event).
//!
//! - **Edit mode** is apart from focus: focus starts editing (unless an arrow action moved it
//!   there), `ui_text_submit` starts it on a focused field, submit and `ui_cancel` end it and
//!   keep the focus, focus loss ends it.
//! - **Parts**: a control `text_clip` clipping the text to the band between the margins and a
//!   label `text` inside it showing the text (the placeholder, or secret characters), moved by
//!   the scroll offset; shaping and glyph drawing stay the label's.
//! - **Drawing** (under the parts): the box, the focus box, the clear button, the selection,
//!   the caret and the composition's underline.
//! - **Context menu**: a `popup_menu` owned by the field (Cut, Copy, Paste, Select All, Clear,
//!   Undo, Redo; item ids are the `MENU_*` options).

use std::collections::{HashMap, HashSet};

use luna_ecs::{ChangeCursor, Entity, EventCursor, Registry, Symbol, component};
use luna_platform::{
    ImeArea, ImeRequest, ImeSurrounding, InputEvent as Device, KeyInput, Services, TextPurpose,
};
use luna_platform_module::{
    Action, INPUT_CAUSE_AGENT, INPUT_IME_COMMIT, INPUT_IME_DELETE_SURROUNDING, INPUT_IME_PREEDIT,
    INPUT_KEY, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_REPEAT, INPUT_TEXT,
    InputEvent, KeyboardState, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT, PLATFORM,
};
use luna_text::{ShapedText, TextBuffer};

use crate::draw::DrawList;
use crate::events::{CAUSE_AGENT, CAUSE_API, CAUSE_KEY, CAUSE_POINTER, CAUSE_TEXT, emit, event};
use crate::layout::MeasureFn;
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX,
};
use crate::style::{StyleBox, value};
use crate::text::TEXT_BLOB;
use crate::*;

/// Blob of a line edit: the text shown while it holds none (Godot's `placeholder_text`).
pub const PLACEHOLDER_BLOB: &str = "luna-ui::placeholder";
/// Part name of the control clipping a line edit's text.
pub const CLIP_PART: &str = "text_clip";
/// Part name of the label showing a line edit's text.
pub const TEXT_PART: &str = "text";

/// Context menu options (Godot's `MenuItems`), for [`menu_option`].
pub const MENU_CUT: u32 = 0;
pub const MENU_COPY: u32 = 1;
pub const MENU_PASTE: u32 = 2;
pub const MENU_CLEAR: u32 = 3;
pub const MENU_SELECT_ALL: u32 = 4;
pub const MENU_UNDO: u32 = 5;
pub const MENU_REDO: u32 = 6;

/// `UiTextEdit::virtual_keyboard_type` values (Godot's `VirtualKeyboardType`).
pub const KEYBOARD_TYPE_DEFAULT: u8 = 0;
pub const KEYBOARD_TYPE_MULTILINE: u8 = 1;
pub const KEYBOARD_TYPE_NUMBER: u8 = 2;
pub const KEYBOARD_TYPE_NUMBER_DECIMAL: u8 = 3;
pub const KEYBOARD_TYPE_PHONE: u8 = 4;
pub const KEYBOARD_TYPE_EMAIL_ADDRESS: u8 = 5;
pub const KEYBOARD_TYPE_PASSWORD: u8 = 6;
pub const KEYBOARD_TYPE_URL: u8 = 7;

/// The context menu: option (the item's id) and its text's message; `None` separates groups.
pub(crate) const MENU: [Option<(u32, &str)>; 9] = [
    Some((MENU_CUT, "ui.edit.cut")),
    Some((MENU_COPY, "ui.edit.copy")),
    Some((MENU_PASTE, "ui.edit.paste")),
    None,
    Some((MENU_SELECT_ALL, "ui.edit.select_all")),
    Some((MENU_CLEAR, "ui.edit.clear")),
    None,
    Some((MENU_UNDO, "ui.edit.undo")),
    Some((MENU_REDO, "ui.edit.redo")),
];

/// Seconds within which a second left press near the first is a double click.
const DOUBLE_CLICK: f64 = 0.5;
/// Seconds after a double click within which a third press selects everything (Godot's).
const TRIPLE_CLICK: f64 = 0.6;
/// Units a press may be from the last one and still count as its double or triple click.
const CLICK_TOLERANCE: f32 = 5.0;

component! {
    /// What text fields share (Godot's LineEdit properties): whether the text can be changed
    /// (`editable`), at most `max_length` chars (0: any), shown as `secret_char`s while
    /// `secret`, and which features are on. `luna.ui` writes the state below: `editing` (edit
    /// mode, apart from focus), the `caret` column, the `selection` (`[from, to]`, nothing when
    /// equal) and its `anchor`, and the context `menu` window once shown.
    pub struct UiTextEdit {
        pub menu: Option<Entity>,
        pub max_length: u32,
        pub secret_char: u32,
        pub caret: u32,
        pub selection: [u32; 2],
        pub anchor: u32,
        // `KEYBOARD_TYPE_*`.
        pub virtual_keyboard_type: u8,
        pub editable: bool,
        pub secret: bool,
        pub select_all_on_focus: bool,
        pub context_menu: bool,
        pub shortcut_keys: bool,
        pub selecting: bool,
        pub deselect_on_focus_loss: bool,
        pub drag_and_drop: bool,
        pub middle_mouse_paste: bool,
        pub virtual_keyboard: bool,
        pub caret_mid_grapheme: bool,
        pub backspace_composite: bool,
        pub caret_force_displayed: bool,
        pub editing: bool,
    }
}

impl Default for UiTextEdit {
    fn default() -> Self {
        UiTextEdit {
            menu: None,
            max_length: 0,
            secret_char: '•' as u32,
            caret: 0,
            selection: [0; 2],
            anchor: 0,
            virtual_keyboard_type: KEYBOARD_TYPE_DEFAULT,
            editable: true,
            secret: false,
            select_all_on_focus: false,
            context_menu: true,
            shortcut_keys: true,
            selecting: true,
            deselect_on_focus_loss: true,
            drag_and_drop: true,
            middle_mouse_paste: true,
            virtual_keyboard: true,
            caret_mid_grapheme: false,
            backspace_composite: false,
            caret_force_displayed: false,
            editing: false,
        }
    }
}

component! {
    /// A line edit: the text's `alignment` (`text::ALIGN_*`), a `clear_button` while it has
    /// text, a minimum as wide as the text (`expand_to_text_length`), no box (`flat`), and
    /// whether submitting keeps edit mode. `luna.ui` writes the rest: the `scroll` offset (≤ 0)
    /// fitted to the field's width, and the press state (a selection being made, the last clicks, a drag
    /// attempt, the clear button held).
    #[derive(Default)]
    pub struct UiLineEdit {
        pub last_click: f64,
        pub last_double: f64,
        pub scroll: f32,
        pub click_at: [f32; 2],
        pub double_at: [f32; 2],
        pub alignment: u8,
        pub clear_button: bool,
        pub expand_to_text_length: bool,
        pub flat: bool,
        pub keep_editing_on_submit: bool,
        pub creating: bool,
        pub double_click: bool,
        pub drag_attempt: bool,
        pub clear_pressed: bool,
        pub clear_inside: bool,
        pub pending_select_all: bool,
    }
}

component! {
    /// Input of `luna.ui.line_edit.v1` `select`.
    #[derive(Default)]
    pub struct LineEditSelect { pub node: Option<Entity>, pub from: i32, pub to: i32 }
}

component! {
    /// Input of `luna.ui.line_edit.v1` `edit`.
    #[derive(Default)]
    pub struct LineEditEdit { pub node: Option<Entity>, pub edit: u32 }
}

component! {
    /// Input of `luna.ui.line_edit.v1` `menu_option`.
    #[derive(Default)]
    pub struct LineEditMenu { pub node: Option<Entity>, pub option: u32 }
}

component! {
    /// Input of `luna.ui.line_edit.v1` `spin_box_apply`.
    #[derive(Default)]
    pub struct SpinBoxApply { pub node: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.line_edit.v1` entries.
    #[derive(Default)]
    pub struct LineEditDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.line_edit.v1`: selection, edit mode, the context menu's
    /// actions and spin box commits from any module.
    pub mod line_edit_api = "luna.ui.line_edit.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn select(LineEditSelect) -> LineEditDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn edit(LineEditEdit) -> LineEditDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn menu_option(LineEditMenu) -> LineEditDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn spin_box_apply(SpinBoxApply) -> LineEditDone;
    }
}

/// Provides `luna.ui.line_edit.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(line_edit_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let field = |w: &Registry, e: Option<Entity>| {
        e.filter(|&e| w.contains(e) && w.get::<UiLineEdit>(e).is_some())
    };
    let done = match call.entry {
        0 => {
            let Ok(i) = call.input::<LineEditSelect>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            match field(w, i.node) {
                Some(e) => {
                    select(w, e, i.from as i64, i.to as i64);
                    OK
                }
                None => NOT_FOUND,
            }
        }
        1 => {
            let Ok(i) = call.input::<LineEditEdit>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            match field(w, i.node) {
                Some(e) if i.edit != 0 => {
                    edit(w, e);
                    OK
                }
                Some(e) => {
                    unedit(w, e);
                    OK
                }
                None => NOT_FOUND,
            }
        }
        2 => {
            let Ok(i) = call.input::<LineEditMenu>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            match field(w, i.node) {
                Some(_) if i.option > MENU_REDO => INVALID,
                Some(e) => {
                    menu_option(w, e, i.option);
                    OK
                }
                None => NOT_FOUND,
            }
        }
        _ => {
            let Ok(i) = call.input::<SpinBoxApply>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let spin = i.node.filter(|&e| w.contains(e));
            match spin.map(|e| super::spin_box::apply(w, e)) {
                Some(Ok(())) => OK,
                _ => NOT_FOUND,
            }
        }
    };
    if done != OK {
        return done;
    }
    call.output(&LineEditDone {})
}

/// The text fields' buffers (undo history and composition) and what the spin boxes last
/// showed: module memory kept in the Registry, rebuilt from the text blobs when missing.
pub(crate) static FIELDS: luna_app::Slot<UiTextFields> = luna_app::Slot::new();

#[derive(Default)]
pub struct UiTextFields {
    buffers: luna_ecs::EntityMap<TextBuffer>,
    events: Option<EventCursor>,
    /// Per spin box: the number, prefix and suffix last shown.
    pub(crate) spin: HashMap<Entity, [String; 3]>,
    /// Per field: the size its scroll was fitted to.
    sizes: luna_ecs::EntityMap<[f32; 2]>,
    follow: Option<Follow>,
}

/// What `sync` follows to visit only the line edits whose parts may need updating.
struct Follow {
    /// Changes of a field's own data: its components, text and resolved style.
    own: Vec<ChangeCursor>,
    /// Changes of a field's rect or transform: they only place its text again.
    placed: Vec<ChangeCursor>,
    /// Changes that reach every field: fonts, style boxes, textures, settings.
    every: Vec<ChangeCursor>,
    /// Fields being edited or dragged, visited every frame.
    live: HashSet<Entity>,
}

impl Follow {
    fn new(registry: &mut Registry) -> Self {
        fn comp<T: luna_ecs::Component>(w: &mut Registry) -> ChangeCursor {
            let id = w.register::<T>();
            w.track_changes(id)
        }
        fn blob(w: &mut Registry, name: &str) -> ChangeCursor {
            let id = w.register_blob(name);
            w.track_blob_changes(id)
        }
        let own = vec![
            comp::<UiLineEdit>(registry),
            comp::<UiTextEdit>(registry),
            comp::<UiNode>(registry),
            blob(registry, TEXT_BLOB),
            blob(registry, PLACEHOLDER_BLOB),
            blob(registry, crate::style::RESOLVED_BLOB),
            // Written again when its bound placeholder changed.
            comp::<text::UiText>(registry),
        ];
        let every = vec![
            comp::<text::UiFont>(registry),
            comp::<crate::style::UiStyleBoxEmpty>(registry),
            comp::<crate::style::UiStyleBoxFlat>(registry),
            comp::<crate::style::UiStyleBoxTexture>(registry),
            comp::<crate::style::UiStyleBoxLine>(registry),
            comp::<draw::UiTexture>(registry),
            comp::<UiSettings>(registry),
            blob(registry, text::FONT_DATA_BLOB),
        ];
        Follow {
            own,
            placed: vec![comp::<UiRect>(registry), comp::<UiGlobal>(registry)],
            every,
            live: HashSet::new(),
        }
    }

    /// The line edits to visit this frame and those only to place again; `None` for all of
    /// them.
    fn changed(&mut self, registry: &Registry) -> Option<(HashSet<Entity>, HashSet<Entity>)> {
        let mut out: HashSet<Entity> = std::mem::take(&mut self.live);
        let mut placed = HashSet::new();
        let mut every = false;
        for c in &mut self.every {
            every |= registry.read_changes(c).is_none_or(|l| !l.is_empty());
        }
        for c in &mut self.own {
            match registry.read_changes(c) {
                Some(l) => out.extend(l),
                None => every = true,
            }
        }
        // Every node's rect changes on a resize: only the fields' matter. A field is synced in
        // full first, which keeps its buffer.
        let kept = FIELDS.read(registry);
        let field = |e: &&Entity| kept.as_ref().is_some_and(|f| f.buffers.contains_key(*e));
        for c in &mut self.placed {
            match registry.read_changes(c) {
                Some(l) => placed.extend(l.iter().filter(field).filter(|e| !out.contains(*e))),
                None => every = true,
            }
        }
        (!every).then_some((out, placed))
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiTextEdit>();
    registry.register::<UiLineEdit>();
    registry.register_blob(PLACEHOLDER_BLOB);
}

/// Defines the kind `line_edit` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "line_edit", "LineEdit") {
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
            (UiTextEdit::default(), UiLineEdit::default(), mouse, focus),
        );
    }
}

/// Godot's I-beam cursor shape (`UiMouse::cursor`).
pub const CURSOR_IBEAM: u8 = 1;

/// The theme items a line edit reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiLineEdit>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "normal"),
                (DATA_STYLEBOX, "read_only"),
                (DATA_STYLEBOX, "focus"),
                (DATA_FONT, "font"),
                (DATA_FONT_SIZE, "font_size"),
                (DATA_COLOR, "font_color"),
                (DATA_COLOR, "font_uneditable_color"),
                (DATA_COLOR, "font_placeholder_color"),
                (DATA_COLOR, "font_selected_color"),
                (DATA_COLOR, "font_outline_color"),
                (DATA_COLOR, "caret_color"),
                (DATA_COLOR, "selection_color"),
                (DATA_COLOR, "clear_button_color"),
                (DATA_COLOR, "clear_button_color_pressed"),
                (DATA_CONSTANT, "outline_size"),
                (DATA_CONSTANT, "caret_width"),
                (DATA_CONSTANT, "minimum_character_width"),
                (DATA_ICON, "clear"),
            ]
        })
}

// The buffer behind a field.

fn blob_text(registry: &mut Registry, e: Entity, name: &str) -> String {
    let id = registry.register_blob(name);
    String::from_utf8_lossy(registry.blob(e, id).unwrap_or_default()).into_owned()
}

/// Field `e`'s buffer, in step with its text blob and `UiTextEdit`.
fn load(registry: &mut Registry, e: Entity) -> Option<TextBuffer> {
    let te = *registry.get::<UiTextEdit>(e)?;
    let text = blob_text(registry, e, TEXT_BLOB);
    let mut fields = FIELDS.take(registry).unwrap_or_default();
    let mut b = fields.buffers.remove(&e).unwrap_or_default();
    FIELDS.put(registry, fields);
    b.max_length = te.max_length;
    b.mid_grapheme = te.caret_mid_grapheme;
    b.backspace_composite = te.backspace_composite;
    b.selecting = te.selecting;
    if b.text() != text {
        // Written from outside: Godot's `set_text`.
        b.set_text(&text);
        return Some(b);
    }
    if te.max_length > 0 && b.len() > te.max_length {
        b.set_max_length(te.max_length);
        return Some(b);
    }
    b.set_caret(te.caret);
    let [from, to] = te.selection;
    b.restore_selection((from < to).then_some(from..to), te.anchor);
    Some(b)
}

/// Writes `b` back: the text blob, `UiTextEdit`'s caret and selection, and the shown text.
fn store(registry: &mut Registry, e: Entity, b: TextBuffer) {
    let id = registry.register_blob(TEXT_BLOB);
    if registry.blob(e, id) != Some(b.text().as_bytes()) {
        registry.set_blob(e, id, b.text().as_bytes().to_vec());
    }
    if let Some(&te) = registry.get::<UiTextEdit>(e) {
        let s = b.selection().map_or([0; 2], |s| [s.start, s.end]);
        let new = UiTextEdit {
            caret: b.caret(),
            selection: s,
            anchor: b.anchor(),
            ..te
        };
        put(registry, e, new);
    }
    let shown = shown_text(registry, e, &b);
    if let Some(l) = part(registry, e, TEXT_PART) {
        let id = registry.register_blob(TEXT_BLOB);
        if registry.blob(l, id) != Some(shown.as_bytes()) {
            registry.set_blob(l, id, shown.into_bytes());
        }
    }
    let mut fields = FIELDS.take(registry).unwrap_or_default();
    fields.buffers.insert(e, b);
    FIELDS.put(registry, fields);
}

/// Runs `f` on field `e`'s buffer and writes it back.
fn with<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut Registry, &mut TextBuffer) -> R,
) -> Option<R> {
    let mut b = load(registry, e)?;
    let r = f(registry, &mut b);
    store(registry, e, b);
    Some(r)
}

fn put<T: luna_ecs::Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) {
    if registry.get::<T>(e) != Some(&v) {
        registry.insert(e, (v,));
    }
}

fn edit_le(registry: &mut Registry, e: Entity, f: impl FnOnce(&mut UiLineEdit)) {
    if let Some(&le) = registry.get::<UiLineEdit>(e) {
        let mut new = le;
        f(&mut new);
        put(registry, e, new);
    }
}

fn edit_te(registry: &mut Registry, e: Entity, f: impl FnOnce(&mut UiTextEdit)) {
    if let Some(&te) = registry.get::<UiTextEdit>(e) {
        let mut new = te;
        f(&mut new);
        put(registry, e, new);
    }
}

/// Field `e`'s placeholder: its `UiText` key resolved, else its `placeholder` blob.
pub(crate) fn placeholder(registry: &Registry, e: Entity) -> String {
    let bound = text::resolved(registry, e, |r| r.key.clone()).flatten();
    bound.unwrap_or_else(|| text::blob_string(registry, e, PLACEHOLDER_BLOB))
}

/// What field `e` shows: the placeholder while text and composition are empty, secret
/// characters while `secret`, else the text with the composition at the caret. Line breaks
/// show as spaces.
fn shown_text(registry: &mut Registry, e: Entity, b: &TextBuffer) -> String {
    let te = registry.get::<UiTextEdit>(e).copied().unwrap_or_default();
    let shown = if b.is_empty() && b.ime().0.is_empty() {
        placeholder(registry, e)
    } else if te.secret {
        let c = char::from_u32(te.secret_char).unwrap_or('•');
        let n = b.len() as usize + b.ime().0.chars().count();
        std::iter::repeat_n(c, n).collect()
    } else {
        b.display()
    };
    shown.replace(['\n', '\r'], " ")
}

// Events.

fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        CAUSE_POINTER
    }
}

fn key_cause(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        CAUSE_KEY
    }
}

fn emit_text(registry: &mut Registry, e: Entity, kind: &str, cause: u32, text: &str) {
    let ev = event(registry, kind, cause, e);
    emit(registry, ev, text.as_bytes());
}

fn toggled(registry: &mut Registry, e: Entity, on: bool, cause: u32, cancel: bool) {
    let mut ev = event(registry, "editing_toggled", cause, e);
    ev.i[0] = on as i64;
    emit(registry, ev, &[]);
    super::spin_box::editing_toggled(registry, e, on, cancel);
}

/// The text changed: an undo step, then `text_changed` (the text as payload).
fn changed(registry: &mut Registry, e: Entity, b: &mut TextBuffer, cause: u32) {
    b.commit();
    emit_text(registry, e, "text_changed", cause, b.text());
    super::spin_box::text_changed(registry, e, b.text());
}

/// Inserts `s` at the caret; what did not fit is reported with `text_change_rejected`.
fn insert(registry: &mut Registry, e: Entity, b: &mut TextBuffer, s: &str, cause: u32) {
    if let Some(rejected) = b.insert_at_caret(s) {
        emit_text(registry, e, "text_change_rejected", cause, &rejected);
    }
}

// Edit mode.

fn is_focused(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiState>(e)
        .is_some_and(|s| s.flags & STATE_FOCUSED != 0)
}

fn services(registry: &Registry) -> Option<Services> {
    luna_platform_module::services(registry)
}

fn purpose(te: &UiTextEdit) -> TextPurpose {
    TextPurpose::ALL[(te.virtual_keyboard_type as usize).min(7)]
}

/// Starts edit mode on focused field `e` (Godot's `_edit`); returns whether it started.
fn start_editing(registry: &mut Registry, e: Entity) -> bool {
    let Some(&te) = registry.get::<UiTextEdit>(e) else {
        return false;
    };
    if !te.editable || te.editing {
        return false;
    }
    let held = registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<luna_platform_module::PointerState>(p))
        .is_some_and(|p| p.buttons & 1 != 0);
    edit_te(registry, e, |t| t.editing = true);
    if te.select_all_on_focus {
        if held {
            edit_le(registry, e, |l| l.pending_select_all = true);
        } else {
            select_all(registry, e);
        }
    }
    if let Some(s) = services(registry) {
        let area = ime_area(registry, e).unwrap_or(ImeArea {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });
        s.request_ime(ImeRequest::Enable {
            purpose: purpose(&te),
            area,
        });
        if te.virtual_keyboard && !held {
            s.show_virtual_keyboard(purpose(&te));
        }
    }
    true
}

/// Puts field `e` in edit mode (Godot's `edit`): grabs the focus first when it lacks it (which
/// starts editing), else starts editing. Emits nothing itself.
pub fn edit(registry: &mut Registry, e: Entity) {
    if !is_focused(registry, e) {
        let _ = input::focus_grab(registry, e, false, CAUSE_API);
        return;
    }
    start_editing(registry, e);
}

/// Puts field `e` in edit mode with a hidden focus and emits `editing_toggled` once if edit mode
/// started (focus taken here starts it and emits).
fn edit_reported(registry: &mut Registry, e: Entity, cause: u32) {
    if !is_focused(registry, e) {
        let _ = input::focus_grab(registry, e, true, cause);
        return;
    }
    if start_editing(registry, e) {
        toggled(registry, e, true, cause, false);
    }
}

/// Leaves edit mode (Godot's `unedit`): the composition is applied, the virtual keyboard
/// hidden, and the selection dropped unless kept for a drag. Emits nothing itself.
pub fn unedit(registry: &mut Registry, e: Entity) {
    let Some(&te) = registry.get::<UiTextEdit>(e) else {
        return;
    };
    edit_te(registry, e, |t| t.editing = false);
    let drag = registry
        .get::<UiLineEdit>(e)
        .is_some_and(|l| l.drag_attempt);
    with(registry, e, |registry, b| {
        insert_ime(registry, e, b, CAUSE_API);
        if te.deselect_on_focus_loss && !drag {
            b.deselect();
        }
    });
    if let Some(s) = services(registry) {
        s.request_ime(ImeRequest::Disable);
        s.hide_virtual_keyboard();
        s.set_copy_text(None);
    }
}

/// Applies the composition (Godot's `apply_ime`); returns whether text was inserted.
fn insert_ime(registry: &mut Registry, e: Entity, b: &mut TextBuffer, cause: u32) -> bool {
    let ime = b.ime().0.to_string();
    if ime.is_empty() {
        return false;
    }
    b.cancel_ime();
    insert(registry, e, b, &ime, cause);
    true
}

/// Focus came to line edit `e`: edit mode starts unless an arrow action brought it, with
/// `editing_toggled`.
pub(crate) fn focus_entered(registry: &mut Registry, e: Entity, cause: u32) {
    if registry.get::<UiLineEdit>(e).is_none() {
        return;
    }
    let arrows = ["ui_up", "ui_down", "ui_left", "ui_right"];
    let by_arrow = arrows.iter().any(|n| {
        luna_platform_module::action(registry, n)
            .and_then(|a| registry.get::<Action>(a))
            .is_some_and(|a| a.pressed != 0)
    });
    if !by_arrow && start_editing(registry, e) {
        toggled(registry, e, true, cause, false);
    }
}

/// Focus left line edit `e`: edit mode ends with `editing_toggled`, or the selection drops.
pub(crate) fn focus_exited(registry: &mut Registry, e: Entity, cause: u32) {
    let (Some(&te), Some(&le)) = (registry.get::<UiTextEdit>(e), registry.get::<UiLineEdit>(e))
    else {
        return;
    };
    if te.editing {
        unedit(registry, e);
        toggled(registry, e, false, cause, false);
    } else if te.deselect_on_focus_loss && !le.drag_attempt {
        deselect(registry, e);
    }
}

// Selection and text from code.

/// Selects columns `from..to` of field `e` (Godot's `select`): (0, 0) deselects, `to` below 0
/// or past the end is the end, an empty range changes nothing.
pub fn select(registry: &mut Registry, e: Entity, from: i64, to: i64) {
    with(registry, e, |_, b| b.select(from, to));
}

/// Selects all of field `e`'s text (with no text the caret goes to the start).
pub fn select_all(registry: &mut Registry, e: Entity) {
    with(registry, e, |_, b| b.select_all());
}

pub fn deselect(registry: &mut Registry, e: Entity) {
    with(registry, e, |_, b| b.deselect());
}

/// Moves field `e`'s caret to `column` (at most the end).
pub fn set_caret_column(registry: &mut Registry, e: Entity, column: u32) {
    with(registry, e, |_, b| b.set_caret(column));
}

/// Inserts `s` at field `e`'s caret (Godot's `insert_text_at_caret`): emits
/// `text_change_rejected` for what does not fit, not `text_changed`.
pub fn insert_text_at_caret(registry: &mut Registry, e: Entity, s: &str) {
    with(registry, e, |registry, b| {
        insert(registry, e, b, s, CAUSE_API);
        b.commit();
    });
}

/// Deletes columns `from..to` of field `e`, with `text_changed` (Godot's `delete_text`).
pub fn delete_text(registry: &mut Registry, e: Entity, from: u32, to: u32) -> Result<(), String> {
    with(registry, e, |registry, b| {
        b.delete_text(from, to)?;
        changed(registry, e, b, CAUSE_API);
        Ok(())
    })
    .unwrap_or_else(|| Err(format!("entity {} is no line edit", e.to_bits())))
}

/// Replaces field `e`'s text keeping the selection (Godot's `set_text_with_selection`); emits
/// nothing.
pub fn set_text_with_selection(registry: &mut Registry, e: Entity, text: &str) {
    with(registry, e, |_, b| {
        b.set_text_with_selection(text);
    });
}

/// The selected text of field `e`.
pub fn selected_text(registry: &mut Registry, e: Entity) -> String {
    with(registry, e, |_, b| b.selected_text().to_string()).unwrap_or_default()
}

pub fn has_undo(registry: &mut Registry, e: Entity) -> bool {
    with(registry, e, |_, b| b.has_undo()).unwrap_or(false)
}

pub fn has_redo(registry: &mut Registry, e: Entity) -> bool {
    with(registry, e, |_, b| b.has_redo()).unwrap_or(false)
}

/// The composition shown at field `e`'s caret and its caret and selected length.
pub fn ime_text(registry: &mut Registry, e: Entity) -> (String, [u32; 2]) {
    with(registry, e, |_, b| {
        let (t, s) = b.ime();
        (t.to_string(), s)
    })
    .unwrap_or_default()
}

/// A screen reader's action on field `e`: `set_value` replaces the text and
/// `replace_selected_text` types over the selection (each one undo step with `text_changed`),
/// `show_context_menu` opens the menu at the caret.
pub(crate) fn a11y_action(
    registry: &mut Registry,
    e: Entity,
    action: &str,
    value: &str,
    cause: u32,
) {
    let Some(&te) = registry.get::<UiTextEdit>(e) else {
        return;
    };
    match action {
        "set_value" | "replace_selected_text" if te.editable => {
            with(registry, e, |registry, b| {
                if action == "set_value" {
                    b.select_all();
                }
                b.delete_selection();
                insert(registry, e, b, value, cause);
                changed(registry, e, b, cause);
            });
        }
        "show_context_menu" if te.context_menu => open_menu_at_caret(registry, e),
        _ => {}
    }
}

/// Runs a context menu action on field `e` (Godot's `menu_option`, `MENU_*`), as its menu item
/// would, with `text_changed` where the text changed.
pub fn menu_option(registry: &mut Registry, e: Entity, option: u32) {
    menu_action(registry, e, option, CAUSE_API);
}

fn menu_action(registry: &mut Registry, e: Entity, option: u32, cause: u32) {
    let Some(&te) = registry.get::<UiTextEdit>(e) else {
        return;
    };
    match option {
        MENU_CUT if te.editable => cut(registry, e, cause),
        MENU_CUT | MENU_COPY => copy(registry, e),
        MENU_PASTE => paste(registry, e, cause),
        MENU_CLEAR => clear(registry, e, cause),
        MENU_SELECT_ALL => select(registry, e, 0, -1),
        MENU_UNDO | MENU_REDO if te.editable => {
            with(registry, e, |registry, b| {
                let moved = if option == MENU_UNDO {
                    b.undo()
                } else {
                    b.redo()
                };
                if moved {
                    emit_text(registry, e, "text_changed", cause, b.text());
                }
            });
        }
        _ => {}
    }
}

fn copy(registry: &mut Registry, e: Entity) {
    let secret = registry.get::<UiTextEdit>(e).is_some_and(|t| t.secret);
    let s = selected_text(registry, e);
    if !s.is_empty()
        && !secret
        && let Some(svc) = services(registry)
    {
        svc.set_clipboard(&s);
    }
}

fn cut(registry: &mut Registry, e: Entity, cause: u32) {
    copy(registry, e);
    with(registry, e, |registry, b| {
        if b.delete_selection() {
            changed(registry, e, b, cause);
        }
    });
}

/// The clipboard without control characters (Godot's `strip_escapes`).
fn stripped(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

fn paste(registry: &mut Registry, e: Entity, cause: u32) {
    if !registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable) {
        return;
    }
    let Some(svc) = services(registry) else {
        return;
    };
    svc.refresh_clipboard();
    let text = stripped(&svc.clipboard());
    if text.is_empty() {
        return;
    }
    with(registry, e, |registry, b| {
        let before = b.text().to_string();
        b.delete_selection();
        insert(registry, e, b, &text, cause);
        if b.text() != before {
            changed(registry, e, b, cause);
        }
    });
}

/// Empties field `e` (Godot's `clear`): `text_changed` unless it was empty.
pub fn clear(registry: &mut Registry, e: Entity, cause: u32) {
    with(registry, e, |registry, b| {
        let was_empty = b.is_empty();
        b.set_text("");
        b.clear_undo();
        if !was_empty {
            emit_text(registry, e, "text_changed", cause, "");
        }
    });
}

// Geometry.

fn part(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    let sym = registry.symbol(name)?;
    let is = |k: &Entity| {
        registry
            .get::<UiPart>(*k)
            .is_some_and(|p| p.owner == Some(e) && p.part == sym.0)
    };
    // The text part sits inside the clip part.
    let kids = tree::children(registry, e);
    kids.iter().copied().find(is).or_else(|| {
        kids.iter()
            .flat_map(|&k| tree::children(registry, k))
            .find(is)
    })
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

/// The shaped line field `e` shows (its text label's first paragraph).
fn line(registry: &Registry, e: Entity) -> Option<ShapedText> {
    let l = part(registry, e, TEXT_PART)?;
    let shaped = text::shape(registry, l)?;
    let (_, p) = shaped.paras.into_iter().next()?;
    p.shaped().cloned()
}

fn icon_size(registry: &Registry, icon: Option<Entity>) -> [f32; 2] {
    let s = crate::layout::arrangers::split::texture_size(registry, icon);
    [s[0] as f32, s[1] as f32]
}

/// Where field `e`'s text and caret sit (Godot's `x_ofs`, `ofs_max`, `y_ofs`).
struct Geometry {
    size: [f32; 2],
    margins: [f32; 4],
    offset: [f32; 2],
    min: [f32; 2],
    x_ofs: f32,
    ofs_max: f32,
    /// How far the text band ends before the right edge.
    right: f32,
    y_ofs: f32,
    text_w: f32,
    text_h: f32,
    ascent: f32,
    /// The clear button's icon and size while it shows.
    clear: Option<(Entity, [f32; 2])>,
    rtl: bool,
}

fn geometry(registry: &Registry, e: Entity, line: Option<&ShapedText>, draw: bool) -> Geometry {
    let le = registry.get::<UiLineEdit>(e).copied().unwrap_or_default();
    geometry_of(registry, e, &le, line, draw)
}

/// [`geometry`] for field `e` as `le` sets it.
fn geometry_of(
    registry: &Registry,
    e: Entity,
    le: &UiLineEdit,
    line: Option<&ShapedText>,
    draw: bool,
) -> Geometry {
    let te = registry.get::<UiTextEdit>(e).copied().unwrap_or_default();
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let name = if te.editable { "normal" } else { "read_only" };
    let sb = value(registry, e, DATA_STYLEBOX, name)
        .entity()
        .and_then(|b| StyleBox::get(registry, b));
    let margins: [f32; 4] = std::array::from_fn(|s| sb.map_or(0.0, |b| b.margin(s)));
    let (offset, min) = sb.map_or(([0.0; 2], [0.0; 2]), |b| (b.offset(), b.min_size()));
    let rtl = is_rtl(registry, e);
    let [ml, _, mr, _] = margins;
    let text_w = line.map_or(0.0, |l| l.width);
    let font_h = text::string_size(registry, e, "").map_or(0.0, |s| s[1]);
    let (ascent, text_h) = line.map_or((font_h * 0.8, font_h), |l| {
        (l.ascent, (l.ascent + l.descent).max(font_h))
    });
    let int = |v: f32| v.trunc();
    let right_x = if draw {
        int(size[0] - (mr + text_w).ceil())
    } else {
        int(size[0] - mr - text_w)
    };
    let scrolled = le.scroll != 0.0;
    let mut x_ofs = match le.alignment {
        text::ALIGN_H_CENTER if scrolled => ml,
        text::ALIGN_H_CENTER => ml + int((size[0] - ml - mr - text_w) / 2.0).max(0.0),
        text::ALIGN_RIGHT if rtl => ml,
        text::ALIGN_RIGHT => ml.max(right_x),
        _ if rtl => ml.max(right_x),
        _ => ml,
    };
    let mut ofs_max = size[0] - mr;
    let mut right = mr;
    let has_text = !blob_text_ref(registry, e).is_empty();
    let clear = (le.clear_button && te.editable && has_text).then(|| {
        let icon = value(registry, e, DATA_ICON, "clear").entity();
        icon.map(|i| (i, icon_size(registry, Some(i))))
    });
    let clear = clear.flatten();
    if let Some((_, isz)) = clear {
        if le.alignment == text::ALIGN_H_CENTER {
            if !scrolled {
                let center = int((size[0] - ml - mr - text_w - isz[0]) / 2.0);
                x_ofs = ml + center.max(0.0);
            }
            if rtl {
                x_ofs += isz[0];
            }
        } else if rtl {
            x_ofs = (ml + isz[0]).max(x_ofs);
        } else {
            x_ofs = ml.max(x_ofs - isz[0] - mr);
        }
        if !rtl {
            ofs_max -= isz[0];
            right += isz[0];
        }
    }
    let y_area = int(size[1] - min[1]);
    let y_ofs = int(offset[1] + (y_area - text_h) / 2.0);
    Geometry {
        size,
        margins,
        offset,
        min,
        x_ofs,
        ofs_max,
        right,
        y_ofs,
        text_w,
        text_h,
        ascent,
        clear,
        rtl,
    }
}

fn blob_text_ref(registry: &Registry, e: Entity) -> &[u8] {
    registry
        .blob_id(TEXT_BLOB)
        .and_then(|id| registry.blob(e, id))
        .unwrap_or_default()
}

/// The x of a caret at `column` of the shown line, from its start: the leading caret, else
/// the trailing one, else 0.
fn caret_x(line: Option<&ShapedText>, column: u32) -> f32 {
    let Some(l) = line else { return 0.0 };
    let c = l.carets(column);
    c.leading.or(c.trailing).map_or(0.0, |c| c.x)
}

/// The column of the shown line at `x` of field `e`'s rect (Godot's `set_caret_at_pixel_pos`).
fn column_at(registry: &Registry, e: Entity, x: f32) -> Option<u32> {
    let l = line(registry, e)?;
    let g = geometry(registry, e, Some(&l), false);
    let scroll = registry.get::<UiLineEdit>(e)?.scroll;
    let mid = registry.get::<UiTextEdit>(e)?.caret_mid_grapheme;
    let pos = l.hit_test_position(x - g.x_ofs - scroll)?;
    Some(if mid {
        pos
    } else {
        l.closest_character_pos(pos)
    })
}

fn over_clear(registry: &Registry, e: Entity, p: [f32; 2]) -> bool {
    let g = geometry(registry, e, None, false);
    let Some((_, isz)) = g.clear else {
        return false;
    };
    if g.rtl {
        p[0] < g.margins[0] + isz[0]
    } else {
        p[0] > g.size[0] - isz[0] - g.margins[2]
    }
}

/// The scroll offset that keeps the caret (and the composition) in view, as Godot's
/// `set_caret_column` fits it.
fn fitted_scroll(
    registry: &Registry,
    e: Entity,
    le: &UiLineEdit,
    b: &TextBuffer,
    line: Option<&ShapedText>,
) -> f32 {
    let mut scroll = le.scroll;
    let g = geometry_of(registry, e, le, line, false);
    let (ime, [at, sel]) = b.ime();
    let start = b.caret() + if ime.is_empty() { 0 } else { at };
    let end = match (ime.is_empty(), sel) {
        (true, _) => start,
        (false, 0) => b.caret() + ime.chars().count() as u32,
        (false, sel) => start + sel,
    };
    let (a, z) = (caret_x(line, start), caret_x(line, end));
    let (a, z) = (g.x_ofs + a + scroll, g.x_ofs + z + scroll);
    if a.min(z) <= g.x_ofs {
        scroll += g.x_ofs - a.min(z);
    } else if a.max(z) >= g.ofs_max {
        scroll += g.ofs_max - a.max(z);
    }
    if g.text_w + scroll + g.x_ofs < g.ofs_max {
        scroll = g.ofs_max - g.x_ofs - g.text_w;
    }
    scroll.min(0.0)
}

/// Field `e`'s caret in physical pixels, for the IME window.
fn ime_area(registry: &Registry, e: Entity) -> Option<ImeArea> {
    let l = line(registry, e);
    let g = geometry(registry, e, l.as_ref(), false);
    let te = registry.get::<UiTextEdit>(e)?;
    let scroll = registry.get::<UiLineEdit>(e)?.scroll;
    let x = g.x_ofs + scroll + caret_x(l.as_ref(), te.caret);
    let [a, b, c, d, tx, ty] = registry.get::<UiGlobal>(e)?.xform;
    let mut root = e;
    while let Some(p) = tree::parent(registry, root) {
        root = p;
    }
    let scale = registry.get::<UiRoot>(root).map_or(1.0, |r| r.scale);
    let p = |x: f32, y: f32| [a * x + c * y + tx, b * x + d * y + ty];
    let top = p(x, g.y_ofs);
    Some(ImeArea {
        x: top[0] * scale,
        y: top[1] * scale,
        width: 1.0 * scale,
        height: g.text_h * scale,
    })
}

/// The content minimum (Godot's `get_minimum_size`): `minimum_character_width` widths of `W`
/// (or the text with the caret when it expands to it) beside the clear button, a line high,
/// within the larger of the `normal` and `read_only` boxes' minimums.
pub(crate) fn minimum(registry: &Registry, e: Entity, _: f32) -> [f32; 2] {
    let le = registry.get::<UiLineEdit>(e).copied().unwrap_or_default();
    let w = text::string_size(registry, e, "W").unwrap_or([0.0; 2]);
    let chars = value(registry, e, DATA_CONSTANT, "minimum_character_width").int() as f32;
    let mut m = [chars * w[0], w[1]];
    if let Some(l) = line(registry, e) {
        if le.expand_to_text_length {
            let caret = value(registry, e, DATA_CONSTANT, "caret_width").int() as f32;
            m[0] = m[0].max(l.width + caret);
        }
        m[1] = m[1].max(l.ascent + l.descent);
    }
    if le.clear_button {
        let isz = icon_size(registry, value(registry, e, DATA_ICON, "clear").entity());
        m[1] = m[1].max(isz[1]);
        m[0] += isz[0];
    }
    let boxes = ["normal", "read_only"].map(|n| {
        let b = value(registry, e, DATA_STYLEBOX, n).entity();
        b.and_then(|b| StyleBox::get(registry, b))
            .map_or([0.0; 2], |b| b.min_size())
    });
    [
        m[0] + boxes[0][0].max(boxes[1][0]),
        m[1] + boxes[0][1].max(boxes[1][1]),
    ]
}

pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<MeasureFn> {
    registry.get::<UiLineEdit>(e).map(|_| MeasureFn {
        min: minimum,
        height_for_width: false,
    })
}

// Parts.

fn spawn_part(
    registry: &mut Registry,
    e: Entity,
    parent: Entity,
    kind: &str,
    name: &str,
) -> Entity {
    let p = spawn(registry, kind, Some(parent)).expect("a line edit is a node");
    registry.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    let sym = registry.intern(name).0;
    let mouse = UiMouse {
        filter: MOUSE_IGNORE,
        ..UiMouse::default()
    };
    registry.insert(
        p,
        (
            UiPart {
                owner: Some(e),
                part: sym,
            },
            mouse,
        ),
    );
    p
}

/// Spawns the clip and text parts of each of `fields`, which have none, a batch per part.
fn spawn_parts(registry: &mut Registry, fields: &[Entity]) {
    let batch = |registry: &mut Registry, kind: &str, parents: &[Entity], name: &str| {
        let mouse = UiMouse {
            filter: MOUSE_IGNORE,
            ..UiMouse::default()
        };
        let part = UiPart {
            owner: None,
            part: registry.intern(name).0,
        };
        let extra = vec![
            kinds::bytes_of(registry, mouse),
            kinds::bytes_of(registry, part),
        ];
        let parts = kinds::spawn_batch_with(registry, kind, parents, extra);
        let parts = parts.expect("a line edit is a node");
        for (&p, &e) in parts.iter().zip(fields) {
            registry.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
            registry.get_mut::<UiPart>(p).unwrap().owner = Some(e);
        }
        parts
    };
    let clips = batch(registry, "control", fields, CLIP_PART);
    for (&c, &e) in clips.iter().zip(fields) {
        registry.get_mut::<UiCanvas>(c).unwrap().clip_contents = true;
        let first = tree::children(registry, e).into_iter().next();
        if first != Some(c) {
            registry
                .attach(c, e, first)
                .expect("the clip part attaches");
        }
    }
    batch(registry, "label", &clips, TEXT_PART);
}

/// The theme values field `e` gives its text part: its font, its size, its outline and the
/// colour of an empty, editable or read-only field.
fn text_items(
    registry: &Registry,
    e: Entity,
    empty: bool,
) -> [(&'static str, style::ThemeValue); 5] {
    let editable = registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable);
    let colour = if empty {
        "font_placeholder_color"
    } else if editable {
        "font_color"
    } else {
        "font_uneditable_color"
    };
    [
        ("font_color", value(registry, e, DATA_COLOR, colour)),
        (
            "font_outline_color",
            value(registry, e, DATA_COLOR, "font_outline_color"),
        ),
        (
            "outline_size",
            value(registry, e, DATA_CONSTANT, "outline_size"),
        ),
        ("font", value(registry, e, DATA_FONT, "font")),
        ("font_size", value(registry, e, DATA_FONT_SIZE, "font_size")),
    ]
}

/// Gives each of `fields` that has no parts yet its parts in batches, its text part the field's
/// theme values, and both of them their styles, so they are read resolved this frame.
fn add_parts(registry: &mut Registry, fields: &[Entity]) {
    let new: Vec<Entity> = fields
        .iter()
        .copied()
        .filter(|&e| {
            registry.get::<UiNode>(e).is_some()
                && registry.get::<UiLineEdit>(e).is_some()
                && part(registry, e, CLIP_PART).is_none()
                && part(registry, e, TEXT_PART).is_none()
        })
        .collect();
    if new.is_empty() {
        return;
    }
    style::resolve_new(registry, &new);
    spawn_parts(registry, &new);
    let mut labels = Vec::with_capacity(new.len());
    for &e in &new {
        let label = part(registry, e, TEXT_PART).expect("just spawned");
        let empty = blob_text_ref(registry, e).is_empty();
        style::set_overrides(registry, label, text_items(registry, e, empty))
            .expect("the text label is a node");
        labels.push(label);
    }
    style::resolve_new(registry, &labels);
}

/// The clip and text parts of line edit `e`, spawned when missing.
fn parts(registry: &mut Registry, e: Entity) -> (Entity, Entity) {
    let clip = match part(registry, e, CLIP_PART) {
        Some(c) => c,
        None => {
            let c = spawn_part(registry, e, e, "control", CLIP_PART);
            registry.get_mut::<UiCanvas>(c).unwrap().clip_contents = true;
            let first = tree::children(registry, e).into_iter().next();
            if first != Some(c) {
                registry
                    .attach(c, e, first)
                    .expect("the clip part attaches");
            }
            c
        }
    };
    let label = match part(registry, e, TEXT_PART) {
        Some(l) => l,
        None => spawn_part(registry, e, clip, "label", TEXT_PART),
    };
    (clip, label)
}

// The frame.

/// Before layout: applies the frame's context menu choices, drops and drag ends, then keeps each
/// line edit's parts (shown text, its font and colour, the scroll and placement), its drag
/// source and drop target, and the IME of the one being edited.
pub(crate) fn sync(registry: &mut Registry) {
    react(registry);
    let mut fields = FIELDS.take(registry).unwrap_or_default();
    let kept = fields.follow.take();
    FIELDS.put(registry, fields);
    let (mut follow, changed) = match kept {
        Some(mut f) => {
            let changed = f.changed(registry);
            (f, changed)
        }
        None => (Follow::new(registry), None),
    };
    let sorted = |c: HashSet<Entity>| {
        let mut c: Vec<Entity> = c.into_iter().collect();
        c.sort_unstable();
        c
    };
    let (mut fields, placed) = match changed {
        Some((c, p)) => (sorted(c), sorted(p)),
        None => {
            let all = all::<UiLineEdit>(registry).into_iter().map(|(e, _)| e);
            (all.collect(), vec![])
        }
    };
    let placements = {
        let kept = FIELDS.read(registry);
        let registry = &*registry;
        crate::layout::par_map(registry, &placed, |e| {
            let f = kept.as_ref()?;
            let was = f.sizes.get(&e).copied();
            kept_placement(registry, e, was?)
                .or_else(|| placement(registry, e, f.buffers.get(&e)?, was.map(|s| s[0])))
        })
    };
    for (&e, p) in placed.iter().zip(placements) {
        match p {
            Some(p) => place(registry, e, p),
            // Never synced: visited in full.
            None => fields.push(e),
        }
    }
    add_parts(registry, &fields);
    let mut visited = Vec::with_capacity(fields.len());
    for e in fields {
        if registry.get::<UiNode>(e).is_none() || registry.get::<UiLineEdit>(e).is_none() {
            continue;
        }
        let (_, label) = parts(registry, e);
        let te = *registry.get::<UiTextEdit>(e).unwrap();
        if te.editing && !te.editable {
            unedit(registry, e);
            toggled(registry, e, false, CAUSE_API, false);
        }
        let Some(b) = load(registry, e) else { continue };
        let empty = b.is_empty() && b.ime().0.is_empty();
        let te = *registry.get::<UiTextEdit>(e).unwrap();
        style::set_overrides(registry, label, text_items(registry, e, empty))
            .expect("the text label is a node");
        store(registry, e, b);
        let b = load(registry, e).unwrap();
        let width = FIELDS
            .read(registry)
            .and_then(|f| f.sizes.get(&e).map(|s| s[0]));
        visited.push((e, te, b, width));
    }
    // Where each field's parts go, worked out in parallel: a field's placement reads only its
    // own parts.
    let placements = {
        let w = &*registry;
        crate::layout::par_map(w, &(0..visited.len()).collect::<Vec<_>>(), |k| {
            let (e, _, b, width) = &visited[k];
            placement(w, *e, b, *width)
        })
    };
    for ((e, te, b, _), p) in visited.into_iter().zip(placements) {
        if let Some(p) = p {
            place(registry, e, p);
        }
        drag_and_drop(registry, e, &te, &b);
        if te.editing && is_focused(registry, e) {
            offer(registry, e, &te, &b);
        }
        store(registry, e, b);
        let dragging = registry
            .get::<UiLineEdit>(e)
            .is_some_and(|l| l.drag_attempt)
            || registry.get::<UiDragSource>(e).is_some();
        if te.editing || dragging {
            follow.live.insert(e);
        }
    }
    let mut fields = FIELDS.take(registry).unwrap_or_default();
    fields.follow = Some(follow);
    FIELDS.put(registry, fields);
}

/// Where a field's parts sit for its rect: the field with its scroll, its width, and its clip
/// and text parts with their places.
struct Placement {
    le: UiLineEdit,
    size: [f32; 2],
    parts: [(Entity, UiPlace); 2],
}

/// Field `e` placed for its rect: its scroll (started over when its width is not `fitted`, as
/// Godot does on a resize, then fitted to its caret) and where its parts sit.
fn placement(
    registry: &Registry,
    e: Entity,
    b: &TextBuffer,
    fitted: Option<f32>,
) -> Option<Placement> {
    registry.get::<UiNode>(e)?;
    let mut le = *registry.get::<UiLineEdit>(e)?;
    let (clip, label) = (part(registry, e, CLIP_PART)?, part(registry, e, TEXT_PART)?);
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    if fitted != Some(size[0]) {
        le.scroll = 0.0;
    }
    let l = line(registry, e);
    le.scroll = fitted_scroll(registry, e, &le, b, l.as_ref());
    let g = geometry_of(registry, e, &le, l.as_ref(), true);
    let clip_place = UiPlace {
        anchors: [0.0, 0.0, 1.0, 1.0],
        offsets: [g.x_ofs, 0.0, -g.right, 0.0],
        ..*registry.get::<UiPlace>(clip)?
    };
    let scroll = le.scroll;
    let label_place = UiPlace {
        anchors: [0.0; 4],
        offsets: [scroll, g.y_ofs, scroll + g.text_w, g.y_ofs + g.text_h],
        ..*registry.get::<UiPlace>(label)?
    };
    let parts = [(clip, clip_place), (label, label_place)];
    Some(Placement { le, size, parts })
}

/// Field `e`'s placement when it was fitted at size `was` and only its width changed, while
/// its text sits unscrolled at the left, fits the new width and has no clear button beside it:
/// the scroll starts over at 0 and stays there, and its parts keep their places.
fn kept_placement(registry: &Registry, e: Entity, was: [f32; 2]) -> Option<Placement> {
    let size = registry.get::<UiRect>(e)?.size;
    let le = *registry.get::<UiLineEdit>(e)?;
    let te = registry.get::<UiTextEdit>(e)?;
    let clear = le.clear_button && te.editable && !blob_text_ref(registry, e).is_empty();
    let left = le.alignment == text::ALIGN_LEFT && !is_rtl(registry, e);
    if size[1] != was[1] || le.scroll != 0.0 || !left || clear {
        return None;
    }
    let (clip, label) = (part(registry, e, CLIP_PART)?, part(registry, e, TEXT_PART)?);
    let (at, text) = (
        *registry.get::<UiPlace>(clip)?,
        *registry.get::<UiPlace>(label)?,
    );
    let name = if te.editable { "normal" } else { "read_only" };
    let sb = value(registry, e, DATA_STYLEBOX, name).entity();
    let sb = sb.and_then(|b| StyleBox::get(registry, b));
    let [ml, mr] = [0, 2].map(|s| sb.map_or(0.0, |b| b.margin(s)));
    let text_w = text.offsets[2];
    let fits = text.offsets[0] == 0.0 && ml + text_w < size[0] - mr;
    let placed = at.offsets == [ml, 0.0, -mr, 0.0];
    (fits && placed).then_some(Placement {
        le,
        size,
        parts: [(clip, at), (label, text)],
    })
}

fn place(registry: &mut Registry, e: Entity, p: Placement) {
    put(registry, e, p.le);
    for (part, at) in p.parts {
        put(registry, part, at);
    }
    if let Some(mut f) = FIELDS.write(registry) {
        f.sizes.insert(e, p.size);
    }
}

/// Keeps line edit `e` a drop target for text while editable, and a drag source of its
/// selection while a press in it may start a drag.
fn drag_and_drop(registry: &mut Registry, e: Entity, te: &UiTextEdit, b: &TextBuffer) {
    let kind = registry.intern("text").0;
    if te.editable {
        put(
            registry,
            e,
            UiDropTarget {
                kinds: [kind, 0, 0, 0],
                area: [0.0; 4],
            },
        );
    } else if registry.get::<UiDropTarget>(e).is_some() {
        registry.remove::<UiDropTarget>(e);
    }
    let attempt = registry
        .get::<UiLineEdit>(e)
        .is_some_and(|l| l.drag_attempt);
    if attempt && b.selection().is_some() {
        put(
            registry,
            e,
            UiDragSource {
                preview: None,
                kind,
            },
        );
        let data = registry.register_blob(DRAG_DATA);
        let s = b.selected_text().as_bytes();
        if registry.blob(e, data) != Some(s) {
            registry.set_blob(e, data, s.to_vec());
        }
    } else if registry.get::<UiDragSource>(e).is_some() && !dnd_from(registry, e) {
        registry.remove::<UiDragSource>(e);
    }
}

fn dnd_from(registry: &Registry, e: Entity) -> bool {
    registry
        .find_singleton(UI)
        .and_then(|s| registry.get::<UiDrag>(s))
        .is_some_and(|d| d.dragging && d.source == Some(e))
}

/// Tells the platform where the edited field's caret is, the text around it, and what a copy
/// would take.
fn offer(registry: &mut Registry, e: Entity, te: &UiTextEdit, b: &TextBuffer) {
    let Some(s) = services(registry) else { return };
    if let Some(area) = ime_area(registry, e)
        && s.ime().is_some_and(|i| i.area != area)
    {
        s.request_ime(ImeRequest::Update { area });
    }
    if !te.secret && s.ime().is_some() {
        let text = b.text();
        let at = |c: u32| {
            text.char_indices()
                .nth(c as usize)
                .map_or(text.len(), |(i, _)| i)
        };
        let (cursor, anchor) = match b.selection() {
            Some(r) => (
                at(b.caret()),
                at(if b.caret() == r.start { r.end } else { r.start }),
            ),
            None => (at(b.caret()), at(b.caret())),
        };
        let surrounding = ImeSurrounding {
            text: text.to_string(),
            cursor,
            anchor,
        };
        if text.len() <= ImeSurrounding::MAX_TEXT_BYTES
            && s.ime_surrounding().as_ref() != Some(&surrounding)
        {
            let _ = s.set_ime_surrounding(surrounding);
        }
    }
    let copy = (!te.secret)
        .then(|| b.selected_text().to_string())
        .filter(|t| !t.is_empty());
    if s.copy_text() != copy {
        s.set_copy_text(copy);
    }
}

/// Applies the events the frame's routing left for line edits: context menu items pressed,
/// text dropped on a line edit, and drags from one ending.
fn react(registry: &mut Registry) {
    let mut fields = FIELDS.take(registry).unwrap_or_default();
    let mut cursor = fields
        .events
        .take()
        .unwrap_or_else(|| events::cursor(registry));
    let read = events::read(registry, &mut cursor).unwrap_or_default();
    fields.events = Some(cursor);
    FIELDS.put(registry, fields);
    let name =
        |registry: &Registry, k: u32| registry.symbol_name(Symbol(k)).unwrap_or("").to_string();
    for (ev, payload) in read {
        let Some(src) = ev.source.filter(|&s| registry.contains(s)) else {
            continue;
        };
        match name(registry, ev.kind).as_str() {
            "id_pressed" => {
                let owner = registry.get::<UiWindow>(src).and_then(|w| w.owner);
                let field = owner.filter(|&o| {
                    registry.get::<UiLineEdit>(o).is_some()
                        && registry
                            .get::<UiTextEdit>(o)
                            .is_some_and(|t| t.menu == Some(src))
                });
                if let Some(field) = field {
                    menu_action(registry, field, ev.i[0] as u32, ev.cause);
                }
            }
            "dropped" if registry.get::<UiLineEdit>(src).is_some() => {
                let text = String::from_utf8_lossy(&payload).into_owned();
                let at = [ev.f[0] as f32, ev.f[1] as f32];
                drop_text(registry, src, ev.other, &text, at, ev.cause);
            }
            "drag_end" if registry.get::<UiLineEdit>(src).is_some() => {
                drag_ended(registry, src, ev.i[0] != 0);
            }
            _ => {}
        }
    }
}

fn mods(registry: &Registry) -> u32 {
    registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<KeyboardState>(p))
        .map_or(0, |k| k.modifiers)
}

/// Ctrl, or Command on Apple systems: copy instead of move when dragging text.
fn command_held(registry: &Registry) -> bool {
    let bit = if luna_platform::command_is_meta() {
        MOD_META
    } else {
        MOD_CTRL
    };
    mods(registry) & bit != 0
}

/// Godot's `drop_data`: text dropped at `at` (infinite: keep the caret) goes in at the caret;
/// a drag from the field's own selection moves it (copies with Ctrl), a drop on a selection
/// replaces it; the inserted text ends selected.
fn drop_text(
    registry: &mut Registry,
    e: Entity,
    from: Option<Entity>,
    s: &str,
    at: [f32; 2],
    cause: u32,
) {
    if !registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable) {
        return;
    }
    let column = at[0]
        .is_finite()
        .then(|| column_at(registry, e, at[0]))
        .flatten();
    let own = from == Some(e)
        && registry
            .get::<UiLineEdit>(e)
            .is_some_and(|l| l.drag_attempt);
    let ctrl = command_held(registry);
    let mut focus = false;
    with(registry, e, |registry, b| {
        insert_ime(registry, e, b, cause);
        if let Some(c) = column {
            b.set_caret(c);
        }
        let mut tmp = b.caret();
        let sel = b.selection();
        let inside = sel.clone().is_some_and(|r| {
            if ctrl {
                tmp > r.start && tmp < r.end
            } else {
                tmp >= r.start && tmp <= r.end
            }
        });
        if own {
            if !inside {
                if !ctrl {
                    let r = sel.unwrap_or(0..0);
                    if tmp > r.end {
                        tmp -= r.end - r.start;
                    }
                    b.delete_selection();
                }
                b.set_caret(tmp);
                insert(registry, e, b, s, cause);
            }
        } else if let Some(r) = sel.filter(|r| b.caret() >= r.start && b.caret() <= r.end) {
            tmp = r.start;
            b.delete_selection();
            b.set_caret(tmp);
            insert(registry, e, b, s, cause);
            focus = true;
        } else {
            insert(registry, e, b, s, cause);
            focus = true;
        }
        let caret = b.caret();
        b.select(tmp as i64, caret as i64);
        changed(registry, e, b, cause);
    });
    if own {
        edit_le(registry, e, |l| l.drag_attempt = false);
    }
    if focus {
        let _ = input::focus_grab(registry, e, true, cause);
    }
}

/// Godot's `NOTIFICATION_DRAG_END`: a drag of the field's own selection that was dropped
/// elsewhere takes the text away (unless Ctrl copied it).
fn drag_ended(registry: &mut Registry, e: Entity, success: bool) {
    let Some(&le) = registry.get::<UiLineEdit>(e) else {
        return;
    };
    if success && le.drag_attempt {
        let te = *registry.get::<UiTextEdit>(e).unwrap();
        let ctrl = command_held(registry);
        with(registry, e, |registry, b| {
            if te.editable && !ctrl {
                if b.delete_selection() {
                    changed(registry, e, b, CAUSE_POINTER);
                }
            } else if te.deselect_on_focus_loss {
                b.deselect();
            }
        });
    }
    edit_le(registry, e, |l| l.drag_attempt = false);
}

// Pointer input.

fn now(registry: &Registry) -> f64 {
    registry
        .find_singleton(luna_ecs::CORE)
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < CLICK_TOLERANCE
}

/// Pointer input on line edit `e` (Godot's `gui_input` for the mouse): presses place the caret
/// and select (double click a word, triple click everything), drags extend the selection,
/// the clear button clears, the right button opens the context menu, the middle button pastes
/// the primary selection. Returns whether it took the record (button presses).
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if registry.get::<UiLineEdit>(e).is_none() {
        return false;
    }
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let cause = cause_of(r);
    match r.kind {
        INPUT_MOUSE_BUTTON => {
            let pressed = r.flags & INPUT_PRESSED != 0;
            match registry.symbol_name(Symbol(r.code)) {
                Some("Right") if pressed => {
                    right_press(registry, e, p, at, cause);
                    true
                }
                Some("Middle") if pressed => middle_press(registry, e, p, cause),
                Some("Left") if pressed => {
                    left_press(registry, e, p, cause);
                    true
                }
                Some("Left") => {
                    left_release(registry, e, p, cause);
                    false
                }
                _ => false,
            }
        }
        INPUT_POINTER_MOVED => {
            motion(registry, e, p, r.buttons & 1 != 0);
            false
        }
        _ => false,
    }
}

fn right_press(registry: &mut Registry, e: Entity, p: [f32; 2], at: [f32; 2], cause: u32) {
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let column = column_at(registry, e, p[0]);
    with(registry, e, |registry, b| {
        insert_ime(registry, e, b, cause);
        if te.editable
            && b.selection().is_none()
            && let Some(c) = column
        {
            b.set_caret(c);
        }
    });
    if te.context_menu {
        open_menu(registry, e, at);
    }
    if te.editable && !te.editing {
        edit_reported(registry, e, cause);
    }
}

fn middle_press(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) -> bool {
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    if !(te.editable && te.middle_mouse_paste) {
        return false;
    }
    let paste = services(registry).map_or(String::new(), |s| stripped(&s.primary()));
    let column = column_at(registry, e, p[0]);
    with(registry, e, |registry, b| {
        insert_ime(registry, e, b, cause);
        b.deselect();
        if let Some(c) = column {
            b.set_caret(c);
        }
    });
    if !te.editing {
        edit_reported(registry, e, cause);
    }
    if !paste.is_empty() {
        with(registry, e, |registry, b| {
            insert(registry, e, b, &paste, cause);
            changed(registry, e, b, cause);
        });
    }
    true
}

fn set_primary(registry: &Registry, text: &str) {
    if let Some(s) = services(registry) {
        s.set_primary(text);
    }
}

fn left_press(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let le = *registry.get::<UiLineEdit>(e).unwrap();
    with(registry, e, |registry, b| {
        insert_ime(registry, e, b, cause);
    });
    let has_text = !blob_text_ref(registry, e).is_empty();
    if te.editable && has_text && over_clear(registry, e, p) {
        edit_le(registry, e, |l| {
            (l.clear_pressed, l.clear_inside) = (true, true)
        });
        return;
    }
    let t = now(registry);
    let double = t - le.last_click < DOUBLE_CLICK && near(p, le.click_at);
    let triple = !double && t - le.last_double < TRIPLE_CLICK && near(p, le.double_at);
    // A double click starts over, so the next press is a triple click, not another double.
    let last_click = if double { f64::NEG_INFINITY } else { t };
    edit_le(registry, e, |l| {
        (l.last_click, l.click_at) = (last_click, p)
    });
    let shift = mods(registry) & MOD_SHIFT != 0;
    let column = column_at(registry, e, p[0]);
    let mut primary = None;
    let mut state = le;
    state.last_click = last_click;
    state.click_at = p;
    with(registry, e, |_, b| {
        if shift && b.selection().is_none() {
            b.set_anchor(b.caret());
        }
        if let Some(c) = column {
            b.set_caret(c);
        }
        if shift {
            b.fill_selection_to_caret();
            state.creating = true;
            return;
        }
        state.double_click = false;
        if te.selecting && !b.is_empty() {
            if triple {
                b.select_all();
                b.set_caret(0);
                state.double_click = true;
                state.last_double = f64::NEG_INFINITY;
                primary = Some(b.text().to_string());
            } else if double {
                state.last_double = t;
                state.double_at = p;
                if let Some(w) = b.word_at(b.caret()) {
                    let caret = b.caret();
                    b.select(w.start as i64, w.end as i64);
                    b.set_anchor(caret);
                    b.set_caret(w.end);
                    state.double_click = true;
                    state.creating = true;
                }
                primary = Some(b.selected_text().to_string());
            }
        }
        state.drag_attempt = false;
        if !state.double_click {
            let inside = b
                .selection()
                .is_some_and(|s| b.caret() >= s.start && b.caret() <= s.end);
            if !te.secret && te.drag_and_drop && inside {
                state.drag_attempt = true;
            } else {
                b.deselect();
                b.set_anchor(b.caret());
                state.creating = true;
            }
        }
    });
    put(registry, e, state);
    if let Some(text) = primary.filter(|_| !te.secret) {
        set_primary(registry, &text);
    }
    if te.editable && !te.editing {
        edit_reported(registry, e, cause);
    }
}

fn left_release(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let le = *registry.get::<UiLineEdit>(e).unwrap();
    let selected = selected_text(registry, e);
    if !selected.is_empty() && !te.secret {
        set_primary(registry, &selected);
    }
    let has_text = !blob_text_ref(registry, e).is_empty();
    if te.editable && has_text && le.clear_button {
        edit_le(registry, e, |l| l.clear_pressed = false);
        if le.clear_pressed && le.clear_inside && over_clear(registry, e, p) {
            clear(registry, e, cause);
            return;
        }
    }
    let dragging = dnd_from(registry, e);
    let le = *registry.get::<UiLineEdit>(e).unwrap();
    if !le.creating && !le.double_click {
        deselect(registry, e);
    }
    edit_le(registry, e, |l| {
        l.creating = false;
        l.double_click = false;
        if !dragging {
            l.drag_attempt = false;
        }
        l.pending_select_all = false;
    });
    if le.pending_select_all {
        select_all(registry, e);
    }
    if te.editable
        && te.virtual_keyboard
        && let Some(s) = services(registry)
    {
        s.show_virtual_keyboard(purpose(&te));
    }
}

fn motion(registry: &mut Registry, e: Entity, p: [f32; 2], left: bool) {
    let le = *registry.get::<UiLineEdit>(e).unwrap();
    if le.clear_pressed {
        let inside = over_clear(registry, e, p);
        edit_le(registry, e, |l| l.clear_inside = inside);
    }
    if !(left && le.creating) {
        return;
    }
    let column = column_at(registry, e, p[0]);
    with(registry, e, |_, b| {
        if let Some(c) = column {
            b.set_caret(c);
        }
        b.fill_selection_to_caret();
        if le.double_click
            && let Some(s) = b.selection()
        {
            // Whole words.
            let start = b.word_at(s.start).map_or(s.start, |w| w.start);
            let end = b.word_at(s.end).map_or(s.end, |w| w.end);
            let anchor = b.anchor();
            let caret = if b.caret() < anchor { start } else { end };
            b.select(start as i64, end as i64);
            b.set_caret(caret);
        }
    });
}

/// Ends the press bookkeeping of line edit `e` (Godot's `clear_pending_select_all_on_focus`).
pub(crate) fn clear_pending_select_all(registry: &mut Registry, e: Entity) {
    edit_le(registry, e, |l| l.pending_select_all = false);
}

// Keys, text and the IME.

/// `ev` without Shift, for matching caret moves (Shift selects).
fn without_shift(ev: &Device) -> Device {
    match ev {
        Device::Key(k) => {
            let mut modifiers = k.modifiers;
            modifiers.shift = false;
            Device::Key(KeyInput {
                modifiers,
                ..k.clone()
            })
        }
        other => other.clone(),
    }
}

/// A key, text or IME record delivered to focused line edit `e` (Godot's `gui_input` for keys
/// and `NOTIFICATION_OS_IME_UPDATE`); returns whether it took the record.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    payload: &[u8],
    ev: Option<&Device>,
    apple: bool,
) -> bool {
    let (Some(&te), Some(&le)) = (registry.get::<UiTextEdit>(e), registry.get::<UiLineEdit>(e))
    else {
        return false;
    };
    let text = String::from_utf8_lossy(payload).into_owned();
    match r.kind {
        INPUT_TEXT => {
            if !(te.editing && te.editable) {
                return false;
            }
            let s = stripped(&text);
            if s.is_empty() {
                return true;
            }
            with(registry, e, |registry, b| {
                b.delete_selection();
                let before = b.len();
                insert(registry, e, b, &s, CAUSE_TEXT);
                if b.len() != before {
                    changed(registry, e, b, CAUSE_TEXT);
                }
            });
            return true;
        }
        INPUT_IME_PREEDIT => {
            if !te.editing {
                return false;
            }
            let sel = if r.flags & luna_platform_module::INPUT_CARET != 0 {
                let chars = |b: usize| text[..b.min(text.len())].chars().count() as u32;
                let (a, z) = (chars(r.x as usize), chars(r.y as usize));
                [a, z.saturating_sub(a)]
            } else {
                [text.chars().count() as u32, 0]
            };
            with(registry, e, |_, b| b.set_ime(&text, sel));
            return true;
        }
        INPUT_IME_COMMIT => {
            if !(te.editing && te.editable) {
                return false;
            }
            with(registry, e, |registry, b| {
                b.cancel_ime();
                insert(registry, e, b, &text, CAUSE_TEXT);
                changed(registry, e, b, CAUSE_TEXT);
            });
            return true;
        }
        INPUT_IME_DELETE_SURROUNDING => {
            if !(te.editing && te.editable) {
                return false;
            }
            with(registry, e, |registry, b| {
                b.delete_surrounding(r.x as usize, r.y as usize);
                changed(registry, e, b, CAUSE_TEXT);
            });
            return true;
        }
        INPUT_KEY => {}
        // The composition's start and end change nothing.
        _ => return false,
    }
    let Some(ev) = ev else { return false };
    let cause = key_cause(r);
    let pressed = r.flags & INPUT_PRESSED != 0;
    let repeat = r.flags & INPUT_REPEAT != 0;
    let is = |registry: &mut Registry, name: &str| {
        input::action_matches(registry, name, ev, true, apple)
    };
    if te.editable && !te.editing && pressed && !repeat && is(registry, "ui_text_submit") {
        edit_reported(registry, e, cause);
        return true;
    }
    if te.context_menu && is(registry, "ui_menu") {
        if pressed {
            open_menu_at_caret(registry, e);
        }
        return true;
    }
    if te.shortcut_keys {
        for (name, option) in [
            ("ui_copy", MENU_COPY),
            ("ui_text_select_all", MENU_SELECT_ALL),
            ("ui_cut", MENU_CUT),
        ] {
            if is(registry, name) {
                if pressed {
                    menu_action(registry, e, option, cause);
                }
                return true;
            }
        }
    }
    if !te.editing || !pressed {
        return false;
    }
    if !repeat && is(registry, "ui_text_submit") {
        let text = text_of(registry, e);
        emit_text(registry, e, "text_submitted", cause, &text);
        super::spin_box::submitted(registry, e);
        if !le.keep_editing_on_submit && registry.get::<UiTextEdit>(e).is_some_and(|t| t.editing) {
            unedit(registry, e);
            toggled(registry, e, false, cause, false);
        }
        return true;
    }
    if is(registry, "ui_cancel") {
        unedit(registry, e);
        toggled(registry, e, false, cause, true);
        return true;
    }
    if te.shortcut_keys {
        for (name, option) in [
            ("ui_paste", MENU_PASTE),
            ("ui_undo", MENU_UNDO),
            ("ui_redo", MENU_REDO),
        ] {
            if is(registry, name) {
                menu_action(registry, e, option, cause);
                return true;
            }
        }
    }
    let deletes = [
        ("ui_text_backspace_all_to_left", true, false, true),
        ("ui_text_backspace_word", true, true, false),
        ("ui_text_backspace", true, false, false),
        ("ui_text_delete_all_to_right", false, false, true),
        ("ui_text_delete_word", false, true, false),
        ("ui_text_delete", false, false, false),
    ];
    for (name, back, word, all) in deletes {
        if is(registry, name) {
            if te.editable {
                with(registry, e, |registry, b| {
                    let done = if back {
                        b.backspace(word, all)
                    } else {
                        b.delete(word, all)
                    };
                    if done {
                        changed(registry, e, b, cause);
                    }
                });
            }
            return true;
        }
    }
    let shift = r.flags & MOD_SHIFT != 0;
    let bare = without_shift(ev);
    type Move = fn(&mut TextBuffer, bool);
    let moves: [(&[&str], Move); 6] = [
        (&["ui_text_caret_word_left"], |b, s| b.move_left(s, true)),
        (&["ui_text_caret_left"], |b, s| b.move_left(s, false)),
        (&["ui_text_caret_word_right"], |b, s| b.move_right(s, true)),
        (&["ui_text_caret_right"], |b, s| b.move_right(s, false)),
        (
            &[
                "ui_text_caret_up",
                "ui_text_caret_line_start",
                "ui_text_caret_page_up",
            ],
            |b, s| b.move_start(s),
        ),
        (
            &[
                "ui_text_caret_down",
                "ui_text_caret_line_end",
                "ui_text_caret_page_down",
            ],
            |b, s| b.move_end(s),
        ),
    ];
    for (names, f) in moves {
        if names
            .iter()
            .any(|n| input::action_matches(registry, n, &bare, true, apple))
        {
            with(registry, e, |_, b| f(b, shift));
            return true;
        }
    }
    // A printable key types through its text record; the key itself stops here.
    let plain = r.flags & (MOD_CTRL | MOD_ALT | MOD_META) == 0;
    plain && !text.is_empty() && !text.chars().any(char::is_control)
}

fn text_of(registry: &mut Registry, e: Entity) -> String {
    blob_text(registry, e, TEXT_BLOB)
}

// The context menu.

/// Whether line edit `e`'s context menu is shown (Godot's `is_menu_visible`).
pub fn is_menu_visible(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiTextEdit>(e)
        .and_then(|t| t.menu)
        .is_some_and(|m| registry.contains(m) && is_shown(registry, m))
}

/// The context menu of text field `e`, built on first use: a `popup_menu` it owns whose item
/// ids are the `MENU_*` options.
fn menu(registry: &mut Registry, e: Entity) -> Option<Entity> {
    if let Some(m) = registry
        .get::<UiTextEdit>(e)?
        .menu
        .filter(|&m| registry.contains(m))
    {
        return Some(m);
    }
    let m = spawn(registry, "popup_menu", None).ok()?;
    registry.get_mut::<UiWindow>(m)?.owner = Some(e);
    for item in MENU {
        match item {
            Some((option, key)) => {
                widgets::menu::add_item(registry, m, luna_i18n::msg(key), option as i64)
            }
            None => widgets::menu::add_separator(registry, m, "", -1),
        }
        .ok()?;
    }
    edit_te(registry, e, |t| t.menu = Some(m));
    Some(m)
}

/// Updates the items' states (Godot's `_update_context_menu`) and pops the menu up at `at`
/// (the screen's logical units).
fn open_menu(registry: &mut Registry, e: Entity, at: [f32; 2]) {
    let Some(m) = menu(registry, e) else { return };
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let (undo, redo) = (has_undo(registry, e), has_redo(registry, e));
    for i in widgets::menu::menu_items(registry, m) {
        let Some(it) = registry.get_mut::<widgets::menu::UiMenuItem>(i) else {
            continue;
        };
        let disabled = match it.id as u32 {
            _ if it.separator => continue,
            MENU_CUT | MENU_PASTE | MENU_CLEAR => !te.editable,
            MENU_SELECT_ALL => !te.selecting,
            MENU_UNDO => !te.editable || !undo,
            MENU_REDO => !te.editable || !redo,
            _ => false,
        };
        if it.disabled != disabled {
            it.disabled = disabled;
        }
    }
    if let Some(w) = registry.get_mut::<UiWindow>(m) {
        w.position = at;
    }
    let _ = widgets::menu::open_menu(registry, m, None);
}

/// `ui_menu`: the menu opens at the caret, vertically centred on the field.
fn open_menu_at_caret(registry: &mut Registry, e: Entity) {
    let l = line(registry, e);
    let g = geometry(registry, e, l.as_ref(), false);
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let scroll = registry.get::<UiLineEdit>(e).unwrap().scroll;
    let x = g.x_ofs + scroll + caret_x(l.as_ref(), te.caret);
    let font_h = text::string_size(registry, e, "").map_or(0.0, |s| s[1]);
    let y = (g.size[1] + font_h) / 2.0;
    let [a, b, c, d, tx, ty] = registry.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    open_menu(registry, e, [a * x + c * y + tx, b * x + d * y + ty]);
}

// Drawing.

/// Whether node `e` draws as a line edit.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiLineEdit>(e).is_some()
}

/// What a line edit draws under its text (Godot's `NOTIFICATION_DRAW` without the glyphs,
/// which its text label draws): its box, the focus box, the clear button, the selection, the
/// caret and the composition's underline.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let (Some(&te), Some(&le), Some(_)) = (
        registry.get::<UiTextEdit>(e),
        registry.get::<UiLineEdit>(e),
        registry.get::<UiNode>(e),
    ) else {
        return vec![];
    };
    let mut out = DrawList::new();
    let l = line(registry, e);
    let g = geometry(registry, e, l.as_ref(), true);
    let [w, h] = g.size;
    let name = if te.editable { "normal" } else { "read_only" };
    if !le.flat
        && let Some(b) = value(registry, e, DATA_STYLEBOX, name).entity()
    {
        out.style_box(b, [0.0, 0.0, w, h]);
    }
    let state = registry.get::<UiState>(e).map_or(0, |s| s.flags);
    if state & STATE_FOCUS_VISIBLE != 0
        && let Some(b) = value(registry, e, DATA_STYLEBOX, "focus").entity()
    {
        out.style_box(b, [0.0, 0.0, w, h]);
    }
    if let Some((icon, isz)) = g.clear {
        let colour = if le.clear_pressed && le.clear_inside {
            "clear_button_color_pressed"
        } else {
            "clear_button_color"
        };
        let c = value(registry, e, DATA_COLOR, colour).color();
        let x = if g.rtl {
            g.margins[0]
        } else {
            w - isz[0] - g.margins[2]
        };
        let y = (h / 2.0).trunc() - (isz[1] / 2.0).trunc();
        out.texture_rect(icon, [x, y, isz[0], isz[1]], false, c, false);
    }
    let ox = g.x_ofs + le.scroll;
    let band = |r: [f32; 4]| -> Option<[f32; 4]> {
        let [mut x, y, mut rw, rh] = r;
        if x + rw <= g.x_ofs || x > g.ofs_max {
            return None;
        }
        if x < g.x_ofs {
            rw -= g.x_ofs - x;
            x = g.x_ofs;
        }
        if x + rw > g.ofs_max {
            rw = g.ofs_max - x;
        }
        Some([x, y, rw, rh])
    };
    let [from, to] = te.selection;
    if from < to
        && let Some(l) = &l
    {
        let c = value(registry, e, DATA_COLOR, "selection_color").color();
        for r in l.selection(from, to) {
            if let Some(rect) = band([ox + r.start, g.y_ofs, r.end - r.start, g.text_h]) {
                out.rect(rect, c, true, -1.0, false);
            }
        }
    }
    let shown = te.caret_force_displayed || (te.editing && state & STATE_FOCUSED != 0);
    if !shown {
        return out.to_bytes();
    }
    let caret_w = value(registry, e, DATA_CONSTANT, "caret_width")
        .int()
        .max(1) as f32;
    let colour = value(registry, e, DATA_COLOR, "caret_color").color();
    let fields = FIELDS.read(registry);
    let (ime, [at, sel]) =
        fields
            .as_ref()
            .and_then(|f| f.buffers.get(&e))
            .map_or((String::new(), [0; 2]), |b| {
                let (t, s) = b.ime();
                (t.to_string(), s)
            });
    let baseline = g.y_ofs + g.ascent;
    if ime.is_empty() || sel == 0 {
        let column = te.caret + if ime.is_empty() { 0 } else { at };
        let carets = l.as_ref().map(|l| l.carets(column)).unwrap_or_default();
        let empty = blob_text_ref(registry, e).is_empty() && ime.is_empty();
        if empty || (carets.leading.is_none() && carets.trailing.is_none()) {
            let font_h = text::string_size(registry, e, "").map_or(g.text_h, |s| s[1]);
            let y = (g.offset[1] + ((h - g.min[1]).trunc() - font_h) / 2.0).trunc();
            let x = match le.alignment {
                text::ALIGN_H_CENTER => {
                    let center = ((w - g.margins[0] - g.margins[2]) / 2.0).trunc();
                    g.margins[0] + center.max(0.0)
                }
                text::ALIGN_RIGHT if g.rtl => g.x_ofs,
                text::ALIGN_RIGHT => g.ofs_max,
                _ if g.rtl => g.ofs_max,
                _ => g.offset[0],
            };
            out.rect([x, y, caret_w, font_h], colour, true, -1.0, false);
        } else {
            for c in [carets.leading, carets.trailing].into_iter().flatten() {
                let rect = [ox + c.x, baseline + c.y, caret_w, c.height];
                out.rect(rect, colour, true, -1.0, false);
                if carets.leading.is_some_and(|l| l.x == c.x) && carets.trailing.is_some() {
                    break;
                }
            }
        }
    }
    if let Some(l) = l.as_ref().filter(|_| !ime.is_empty()) {
        let n = ime.chars().count() as u32;
        let underline = |out: &mut DrawList, a: u32, z: u32, thick: f32| {
            for r in l.selection(a, z) {
                if let Some(mut rect) = band([ox + r.start, baseline, r.end - r.start, 0.0]) {
                    rect[3] = thick;
                    out.rect(rect, colour, true, -1.0, false);
                }
            }
        };
        underline(&mut out, te.caret, te.caret + n, caret_w);
        if sel > 0 {
            let a = te.caret + at;
            underline(&mut out, a, a + sel, caret_w * 3.0);
        }
    }
    out.to_bytes()
}
