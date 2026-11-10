//! Keys, typed text and the IME on a focused text edit (Godot's TextEdit `gui_input` for keys,
//! `NOTIFICATION_OS_IME_UPDATE` and the focus notifications), and its clipboard.

use luna_ecs::{Entity, Registry};
use luna_platform::{
    ImeArea, ImeRequest, ImeSurrounding, InputEvent as Device, KeyInput, Services, TextPurpose,
};
use luna_platform_module::{
    INPUT_CARET, INPUT_CAUSE_AGENT, INPUT_IME_COMMIT, INPUT_IME_DELETE_SURROUNDING,
    INPUT_IME_PREEDIT, INPUT_KEY, INPUT_PRESSED, INPUT_TEXT, InputEvent, MOD_ALT, MOD_CTRL,
    MOD_META,
};
use luna_text::{MultilineEdit, SelectionMode};

use super::{UiTextArea, edit_caused, mouse, now, view, with_area};
use crate::events::{CAUSE_AGENT, CAUSE_API, CAUSE_KEY, CAUSE_TEXT, emit, event};
use crate::widgets::line_edit::{KEYBOARD_TYPE_MULTILINE, UiTextEdit};
use crate::*;

/// Seconds without an edit after which the typing undo step closes (Godot's
/// `text_edit_idle_detect_sec`).
const IDLE: f64 = 3.0;

/// What the keys keep between frames.
#[derive(Default)]
pub(crate) struct KeyState {
    /// When the text last changed (seconds); the idle timer closes the typing undo step 3 s
    /// later.
    pub last_edit: Option<f64>,
    /// The whole lines one caret last copied or cut (Godot's `cut_copy_line`).
    cut_copy_line: String,
    /// The IME composition, and its caret and selected length (chars).
    ime: String,
    ime_selection: [u32; 2],
    /// Whether the node had the focus at the last tick.
    focused: bool,
}

impl KeyState {
    /// The composition shown at each caret, and its caret and selected length (chars).
    pub(crate) fn ime(&self) -> (&str, [u32; 2]) {
        (&self.ime, self.ime_selection)
    }
}

fn key_cause(r: &InputEvent, cause: u32) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        cause
    }
}

fn services(registry: &Registry) -> Option<Services> {
    luna_platform_module::services(registry)
}

fn is_focused(registry: &Registry, e: Entity) -> bool {
    (registry.get::<UiState>(e)).is_some_and(|s| s.flags & STATE_FOCUSED != 0)
}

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

/// Runs `f` as an input edit of `e`, then shows the main caret (Godot adjusts the viewport
/// after the keys' edits and caret moves).
fn act<R>(
    registry: &mut Registry,
    e: Entity,
    cause: u32,
    f: impl FnOnce(&mut MultilineEdit) -> R,
) -> Option<R> {
    let r = edit_caused(registry, e, cause, |t, _| f(t));
    view::adjust_viewport_to_caret(registry, e, 0);
    r
}

type Edit = fn(&mut MultilineEdit);
type Move = fn(&mut MultilineEdit, bool);

/// A key, text or IME record delivered to focused text edit `e` (Godot's `gui_input` for
/// keys); returns whether it took the record.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    payload: &[u8],
    ev: Option<&Device>,
    apple: bool,
) -> bool {
    let (Some(&te), Some(&ta)) = (registry.get::<UiTextEdit>(e), registry.get::<UiTextArea>(e))
    else {
        return false;
    };
    let text = String::from_utf8_lossy(payload).into_owned();
    match r.kind {
        INPUT_TEXT | INPUT_IME_COMMIT => {
            if !te.editable {
                return false;
            }
            // Typed text is a key press in Godot, which ends a drag of the selection.
            mouse::cancel_text_drag(registry, e);
            let cause = key_cause(r, CAUSE_TEXT);
            if r.kind == INPUT_IME_COMMIT {
                set_ime(registry, e, String::new(), [0, 0], cause);
            }
            type_text(registry, e, &text, ta.overtype, cause);
            crate::widgets::code_edit_assist::typed(registry, e, &text);
            return true;
        }
        INPUT_IME_PREEDIT => {
            if !te.editable {
                return false;
            }
            let sel = if r.flags & INPUT_CARET != 0 {
                let chars = |b: usize| text[..b.min(text.len())].chars().count() as u32;
                let (a, z) = (chars(r.x as usize), chars(r.y as usize));
                [a, z.saturating_sub(a)]
            } else {
                [text.chars().count() as u32, 0]
            };
            set_ime(registry, e, text, sel, key_cause(r, CAUSE_TEXT));
            return true;
        }
        INPUT_IME_DELETE_SURROUNDING => {
            if !te.editable {
                return false;
            }
            let (before, after) = (r.x as usize, r.y as usize);
            act(registry, e, key_cause(r, CAUSE_TEXT), |t| {
                let (l, c) = (t.caret_line(0), t.caret_column(0));
                let line = t.line(l);
                let at = line.char_indices().nth(c).map_or(line.len(), |(b, _)| b);
                let floor = |mut b: usize| {
                    while !line.is_char_boundary(b) {
                        b -= 1;
                    }
                    b
                };
                let start = floor(at.saturating_sub(before));
                let end = floor((at + after).min(line.len()));
                let column = |b: usize| line[..b].chars().count();
                let (from, to) = (column(start), column(end));
                let _ = t.remove_text((l, from), (l, to));
            });
            return true;
        }
        INPUT_KEY => {}
        // The composition's start and end change nothing.
        _ => return false,
    }
    let Some(ev) = ev else { return false };
    let Device::Key(k) = ev else { return false };
    let pressed = r.flags & INPUT_PRESSED != 0;
    let cause = key_cause(r, CAUSE_KEY);
    use crate::widgets::code_edit_assist as assist;
    if let Some(taken) = assist::key(registry, e, ev, k, pressed, apple, cause) {
        return taken;
    }
    // Releases and modifiers alone do nothing.
    let bare_modifier = matches!(
        luna_platform::key_name(&k.key).as_str(),
        "Control" | "Alt" | "Shift" | "Meta" | "Super" | "CapsLock"
    );
    if !pressed || bare_modifier {
        return false;
    }
    mouse::cancel_text_drag(registry, e);
    let is = |registry: &mut Registry, name: &str| {
        input::action_matches(registry, name, ev, true, apple)
    };

    if let Some(f) = crate::widgets::code_edit::key_edit(registry, e, &is) {
        act(registry, e, cause, f);
        return true;
    }
    let edits: [(&str, Edit); 9] = [
        ("ui_text_newline_above", |t| t.new_line(false, true)),
        ("ui_text_newline_blank", |t| t.new_line(false, false)),
        ("ui_text_newline", |t| t.new_line(true, false)),
        ("ui_text_backspace_all_to_left", |t| {
            t.do_backspace(false, true)
        }),
        ("ui_text_backspace_word", |t| t.do_backspace(true, false)),
        ("ui_text_backspace", |t| t.do_backspace(false, false)),
        ("ui_text_delete_all_to_right", |t| t.do_delete(false, true)),
        ("ui_text_delete_word", |t| t.do_delete(true, false)),
        ("ui_text_delete", |t| t.do_delete(false, false)),
    ];
    for (name, f) in edits {
        if is(registry, name) {
            act(registry, e, cause, f);
            return true;
        }
    }
    for name in ["ui_text_scroll_up", "ui_text_scroll_down"] {
        if is(registry, name) {
            view::scroll_action(registry, e, name, false, cause);
            return true;
        }
    }

    if te.shortcut_keys {
        let selects: [(&str, Edit); 4] = [
            ("ui_text_select_all", |t| t.select_all()),
            ("ui_text_select_word_under_caret", |t| {
                t.select_word_under_caret(None)
            }),
            ("ui_text_add_selection_for_next_occurrence", |t| {
                t.add_selection_for_next_occurrence()
            }),
            ("ui_text_skip_selection_for_next_occurrence", |t| {
                t.skip_selection_for_next_occurrence()
            }),
        ];
        for (name, f) in selects {
            if is(registry, name) {
                edit_caused(registry, e, cause, |t, _| f(t));
                return true;
            }
        }
        // The default binding is Escape, so it takes the key only when it did something.
        if is(registry, "ui_text_clear_carets_and_selection")
            && edit_caused(registry, e, cause, |t, _| t.clear_carets_and_selection()) == Some(true)
        {
            return true;
        }
        if is(registry, "ui_cut") {
            cut(registry, e, cause);
            return true;
        }
        if is(registry, "ui_copy") {
            copy(registry, e, cause);
            return true;
        }
        if is(registry, "ui_paste") {
            paste(registry, e, cause);
            return true;
        }
        let edits: [(&str, Edit); 4] = [
            ("ui_undo", |t| t.undo()),
            ("ui_redo", |t| t.redo()),
            ("ui_text_caret_add_below", |t| t.add_caret_at_carets(true)),
            ("ui_text_caret_add_above", |t| t.add_caret_at_carets(false)),
        ];
        for (name, f) in edits {
            if is(registry, name) {
                act(registry, e, cause, f);
                return true;
            }
        }
    }

    if is(registry, "ui_menu") {
        edit_caused(registry, e, cause, |t, _| t.push_current_op());
        if te.context_menu {
            view::adjust_viewport_to_caret(registry, e, 0);
            mouse::open_menu_at_caret(registry, e);
        }
        return true;
    }
    if is(registry, "ui_text_toggle_insert_mode") {
        let overtype = !ta.overtype;
        registry.insert(e, (UiTextArea { overtype, ..ta },));
        return true;
    }
    // shortcut: no caret direction preference is kept for bidirectional text; the key is
    // taken.
    if is(registry, "ui_swap_input_direction") {
        return true;
    }

    let shift = k.modifiers.shift;
    let bare = without_shift(ev);
    let is = |registry: &mut Registry, name: &str| {
        input::action_matches(registry, name, &bare, true, apple)
    };
    let moves: [(&str, Move); 10] = [
        ("ui_text_caret_word_left", |t, s| t.move_caret_left(s, true)),
        ("ui_text_caret_left", |t, s| t.move_caret_left(s, false)),
        ("ui_text_caret_word_right", |t, s| {
            t.move_caret_right(s, true)
        }),
        ("ui_text_caret_right", |t, s| t.move_caret_right(s, false)),
        ("ui_text_caret_up", |t, s| t.move_caret_up(s)),
        ("ui_text_caret_down", |t, s| t.move_caret_down(s)),
        ("ui_text_caret_document_start", |t, s| {
            t.move_caret_document_start(s)
        }),
        ("ui_text_caret_document_end", |t, s| {
            t.move_caret_document_end(s)
        }),
        ("ui_text_caret_line_start", |t, s| {
            t.move_caret_to_line_start(s)
        }),
        ("ui_text_caret_line_end", |t, s| t.move_caret_to_line_end(s)),
    ];
    for (name, f) in moves {
        if is(registry, name) {
            act(registry, e, cause, |t| f(t, shift));
            return true;
        }
    }
    for name in ["ui_text_caret_page_up", "ui_text_caret_page_down"] {
        if is(registry, name) {
            view::scroll_action(registry, e, name, shift, cause);
            return true;
        }
    }
    if is(registry, "ui_focus_mode") {
        let tab_input_mode = !ta.tab_input_mode;
        registry.insert(
            e,
            (UiTextArea {
                tab_input_mode,
                ..ta
            },),
        );
        return true;
    }
    if ta.tab_input_mode && is(registry, "ui_text_indent") {
        if te.editable {
            act(registry, e, cause, |t| t.insert_text_at_caret("\t", None));
        }
        return true;
    }
    // A printable key types through its text record; the key itself stops here.
    let plain = r.flags & (MOD_CTRL | MOD_ALT | MOD_META) == 0;
    // Without the key's text, a logical key of one char is that char.
    let name = luna_platform::key_name(&k.key);
    let typed = if text.is_empty() && name.chars().count() == 1 {
        name
    } else {
        text
    };
    plain && te.editable && typed.chars().any(|c| !c.is_control())
}

/// Types `text` at every caret, char by char, as one typing undo step with the typing before.
fn type_text(registry: &mut Registry, e: Entity, text: &str, overtype: bool, cause: u32) {
    // Godot types no control chars (below a space).
    let chars: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
    if chars.is_empty() {
        return;
    }
    act(registry, e, cause, |t| {
        for c in chars {
            t.handle_unicode_input(c, None, overtype);
        }
    });
}

// The clipboard.

/// Copies text edit `e`'s selection (Godot's `copy`): its selected text, else its carets'
/// whole lines while `empty_selection_clipboard`.
pub fn text_edit_copy(registry: &mut Registry, e: Entity) {
    copy(registry, e, CAUSE_API);
}

/// Cuts text edit `e`'s selection (Godot's `cut`): copies it, then removes it while editable
/// (whole lines without a selection while `empty_selection_clipboard`).
pub fn text_edit_cut(registry: &mut Registry, e: Entity) {
    cut(registry, e, CAUSE_API);
}

/// Pastes the clipboard at text edit `e`'s carets (Godot's `paste`).
pub fn text_edit_paste(registry: &mut Registry, e: Entity) {
    paste(registry, e, CAUSE_API);
}

fn empty_selection_clipboard(registry: &Registry, e: Entity) -> bool {
    (registry.get::<UiTextArea>(e)).is_some_and(|t| t.empty_selection_clipboard)
}

pub(crate) fn copy(registry: &mut Registry, e: Entity, cause: u32) {
    let empty = empty_selection_clipboard(registry, e);
    let copied = edit_caused(registry, e, cause, |t, s| {
        let (text, lines) = t.copy(None, empty)?;
        s.keys.cut_copy_line = lines;
        Some(text)
    });
    if let (Some(Some(text)), Some(svc)) = (copied, services(registry)) {
        svc.set_clipboard(&text);
    }
}

pub(crate) fn cut(registry: &mut Registry, e: Entity, cause: u32) {
    let empty = empty_selection_clipboard(registry, e);
    let copied = act(registry, e, cause, |t| t.cut(None, empty));
    if let Some(Some((text, lines))) = copied {
        with_area(registry, e, |_, _, s| s.keys.cut_copy_line = lines);
        if let Some(svc) = services(registry) {
            svc.set_clipboard(&text);
        }
    }
}

pub(crate) fn paste(registry: &mut Registry, e: Entity, cause: u32) {
    let Some(svc) = services(registry) else {
        return;
    };
    svc.refresh_clipboard();
    let clipboard = svc.clipboard();
    edit_caused(registry, e, cause, |t, s| {
        t.paste(&clipboard, &s.keys.cut_copy_line, None)
    });
    view::adjust_viewport_to_caret(registry, e, 0);
}

// The IME.

/// Reports each caret's line as edited, as the composition shown on it changed (Godot's
/// `_update_ime_text`).
fn ime_lines_edited(registry: &mut Registry, e: Entity, lines: Vec<usize>, cause: u32) {
    for l in lines {
        let mut r = event(registry, "lines_edited_from", cause, e);
        r.i = [l as i64, l as i64];
        emit(registry, r, &[]);
    }
}

/// The composition changed (Godot's `NOTIFICATION_OS_IME_UPDATE`): a new one drops the
/// selection and ends a pending drag.
fn set_ime(registry: &mut Registry, e: Entity, text: String, selection: [u32; 2], cause: u32) {
    let old = super::state(registry, e, |s| (s.keys.ime.clone(), s.keys.ime_selection));
    if old.as_ref() == Some(&(text.clone(), selection)) {
        return;
    }
    let had = old.is_some_and(|(t, _)| !t.is_empty());
    let has = !text.is_empty();
    if !had && has {
        mouse::cancel_text_drag(registry, e);
    }
    let lines = edit_caused(registry, e, cause, |t, s| {
        s.keys.ime = text;
        s.keys.ime_selection = selection;
        if has && t.has_selection(None) {
            t.set_selection_mode(SelectionMode::None);
            t.delete_selection(None);
        }
        t.carets().iter().map(|c| c.line).collect()
    });
    ime_lines_edited(registry, e, lines.unwrap_or_default(), cause);
    view::adjust_viewport_to_caret(registry, e, 0);
}

/// Inserts text edit `e`'s composition at its carets and ends it (Godot's `apply_ime`).
pub(crate) fn apply_ime(registry: &mut Registry, e: Entity) {
    let ime = super::state(registry, e, |s| s.keys.ime.clone()).unwrap_or_default();
    if ime.is_empty() {
        return;
    }
    set_ime(registry, e, String::new(), [0, 0], CAUSE_TEXT);
    act(registry, e, CAUSE_TEXT, |t| {
        t.insert_text_at_caret(&ime, None)
    });
}

/// Where text edit `e`'s main caret shows, in physical pixels, for the IME window.
fn ime_area(registry: &Registry, e: Entity) -> Option<ImeArea> {
    let areas = super::AREAS.read(registry)?;
    let b = &areas.areas.get(&e)?.buffer;
    let [x, y, _, h] = view::text_edit_rect_at(registry, e, b.caret_line(0), b.caret_column(0));
    if x < 0.0 {
        return None;
    }
    let [a, b, c, d, tx, ty] = registry.get::<UiGlobal>(e)?.xform;
    let mut root = e;
    while let Some(p) = tree::parent(registry, root) {
        root = p;
    }
    let scale = registry.get::<UiRoot>(root).map_or(1.0, |r| r.scale);
    Some(ImeArea {
        x: (a * x + c * y + tx) * scale,
        y: (b * x + d * y + ty) * scale,
        width: scale,
        height: h * scale,
    })
}

/// Tells the platform where the main caret is, the text of its line around it, and what a
/// copy would take.
fn offer(registry: &mut Registry, e: Entity) {
    let Some(s) = services(registry) else { return };
    if let Some(area) = ime_area(registry, e)
        && s.ime().is_some_and(|i| i.area != area)
    {
        s.request_ime(ImeRequest::Update { area });
    }
    let Some(areas) = super::AREAS.read(registry) else {
        return;
    };
    let Some(b) = areas.areas.get(&e) else {
        return;
    };
    let b = &b.buffer;
    if s.ime().is_some() {
        let c = &b.carets()[0];
        let text = b.line(c.line).to_string();
        let at = |col: usize| text.char_indices().nth(col).map_or(text.len(), |(i, _)| i);
        let cursor = at(c.column);
        let anchor = if c.selected && c.origin_line == c.line {
            at(c.origin_column)
        } else {
            cursor
        };
        let surrounding = ImeSurrounding {
            text,
            cursor,
            anchor,
        };
        if surrounding.text.len() <= ImeSurrounding::MAX_TEXT_BYTES
            && s.ime_surrounding().as_ref() != Some(&surrounding)
        {
            let _ = s.set_ime_surrounding(surrounding);
        }
    }
    let copy = Some(b.selected_text(None)).filter(|t| !t.is_empty());
    if s.copy_text() != copy {
        s.set_copy_text(copy);
    }
}

/// Text edit `e` got (Godot's `NOTIFICATION_FOCUS_ENTER`: the IME and the virtual keyboard
/// while editable) or lost the focus (`NOTIFICATION_FOCUS_EXIT`: the composition is applied
/// and both go).
pub(crate) fn focus_changed(registry: &mut Registry, e: Entity, focused: bool) {
    let Some(&te) = registry.get::<UiTextEdit>(e) else {
        return;
    };
    with_area(registry, e, |_, _, s| s.keys.focused = focused);
    let purpose = TextPurpose::ALL[KEYBOARD_TYPE_MULTILINE as usize];
    if focused {
        if !te.editable {
            return;
        }
        let Some(s) = services(registry) else { return };
        let area = ime_area(registry, e).unwrap_or(ImeArea {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });
        s.request_ime(ImeRequest::Enable { purpose, area });
        if te.virtual_keyboard {
            s.show_virtual_keyboard(purpose);
        }
        return;
    }
    apply_ime(registry, e);
    if let Some(s) = services(registry) {
        if te.virtual_keyboard {
            s.hide_virtual_keyboard();
        }
        s.request_ime(ImeRequest::Disable);
        s.set_copy_text(None);
    }
}

/// Per frame before layout: the idle timer closing the typing undo step, the focus coming or
/// going, and what the platform is offered while focused and editable.
pub(crate) fn tick(registry: &mut Registry, e: Entity) {
    let last = super::state(registry, e, |s| s.keys.last_edit).flatten();
    if last.is_some_and(|t| now(registry) - t >= IDLE) {
        edit_caused(registry, e, CAUSE_API, |t, s| {
            s.keys.last_edit = None;
            t.push_current_op();
        });
    }
    let focused = is_focused(registry, e);
    if super::state(registry, e, |s| s.keys.focused).unwrap_or(false) != focused {
        focus_changed(registry, e, focused);
    }
    if focused && registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable) {
        offer(registry, e);
    }
}

/// Whether text edit `e` is composing text (Godot's `has_ime_text`).
pub(crate) fn has_ime(registry: &Registry, e: Entity) -> bool {
    super::state(registry, e, |s| !s.keys.ime.is_empty()).unwrap_or(false)
}

/// Cut, copy or paste (`MENU_*`) on text edit `e` through the platform clipboard.
pub(crate) fn clipboard_option(registry: &mut Registry, e: Entity, option: u32, cause: u32) {
    use crate::widgets::line_edit::{MENU_COPY, MENU_CUT, MENU_PASTE};
    match option {
        MENU_CUT => cut(registry, e, cause),
        MENU_COPY => copy(registry, e, cause),
        MENU_PASTE => paste(registry, e, cause),
        _ => {}
    }
}
