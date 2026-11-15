//! The pointer on a text edit (Godot's TextEdit `gui_input` for the mouse): clicks placing the
//! caret, Shift extending, Alt adding or removing carets, double and triple clicks selecting
//! words and lines that grow with drags, gutter clicks, the minimap, the middle button pasting
//! the primary selection, the right button's context menu, and dragging the selection as text.

use luna_ecs::{Entity, EventCursor, Registry, Symbol};
use luna_platform::Services;
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, InputEvent,
    KeyboardState, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT, PLATFORM,
};
use luna_text::SelectionMode;

use super::gutters::{GUTTER_CLICKABLE, GUTTER_DRAW, gutters, text_edit_line_gutter};
use super::{UiTextArea, edit_caused, now, view};
use crate::events::{CAUSE_AGENT, CAUSE_POINTER, emit, event};
use crate::input::{DRAG_DATA, UiDrag, UiDragSource, UiDropTarget};
use crate::widgets::button::CURSOR_POINTING_HAND;
use crate::widgets::line_edit::{
    CURSOR_IBEAM, MENU, MENU_CLEAR, MENU_REDO, MENU_SELECT_ALL, MENU_UNDO, UiTextEdit,
};
use crate::*;

/// Seconds within which a second press near the first is a double click.
const DOUBLE_CLICK: f64 = 0.5;
/// Seconds after a double click within which a third press is a triple click.
const TRIPLE_CLICK: f64 = 0.6;
/// Units a press may be from the last one and still count as its double or triple click.
const CLICK_TOLERANCE: f32 = 5.0;
/// Seconds between selection updates while the button is held still (Godot's
/// `click_select_held`), so the selection follows a scrolling view.
const HELD_STEP: f64 = 0.05;

/// What the pointer keeps between frames.
#[derive(Default)]
pub(crate) struct MouseState {
    last_click: f64,
    click_at: [f32; 2],
    last_double: f64,
    double_at: [f32; 2],
    /// A press on a selection may become a drag of it (Godot's `selection_drag_attempt`), of
    /// this caret's selection.
    pub drag_attempt: Option<usize>,
    /// A drag of text from anywhere is going on (Godot's `drag_action`).
    drag_action: bool,
    /// The selection follows the held button (Godot's `dragging_selection`).
    pub dragging_selection: bool,
    /// Where text dragged over the node would go.
    pub drop_caret: Option<(usize, usize)>,
    /// The pointer, in node units.
    pub at: [f32; 2],
    /// The pointer is over the node.
    inside: bool,
    left_held: bool,
    held_tick: f64,
}

fn mods(registry: &Registry) -> u32 {
    registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<KeyboardState>(p))
        .map_or(0, |k| k.modifiers)
}

/// Ctrl, or Command on Apple systems.
fn command_held(registry: &Registry) -> bool {
    let bit = if luna_platform::command_is_meta() {
        MOD_META
    } else {
        MOD_CTRL
    };
    mods(registry) & bit != 0
}

fn services(registry: &Registry) -> Option<Services> {
    luna_platform_module::services(registry)
}

fn set_primary(registry: &Registry, text: &str) {
    if let Some(s) = services(registry) {
        s.set_primary(text);
    }
}

fn mouse_state<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut MouseState) -> R,
) -> Option<R> {
    super::with_area(registry, e, |_, _, s| f(&mut s.mouse))
}

fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        CAUSE_POINTER
    }
}

/// The line and column under `p` (node units), clamped (Godot's mouse handling).
fn at(registry: &mut Registry, e: Entity, p: [f32; 2]) -> Option<(usize, usize)> {
    view::text_edit_line_column_at(registry, e, p, true, true)
}

/// Pointer input on text edit `e` at `at` (screen units); returns whether it took the record.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if registry.get::<UiTextArea>(e).is_none() {
        return false;
    }
    if let Some(taken) = crate::widgets::code_edit_assist::pointer(registry, e, r, at) {
        return taken;
    }
    if view::wheel(registry, e, r) {
        return true;
    }
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let cause = cause_of(r);
    mouse_state(registry, e, |m| (m.at, m.inside) = (p, true));
    match r.kind {
        INPUT_MOUSE_BUTTON => {
            let pressed = r.flags & INPUT_PRESSED != 0;
            match registry.symbol_name(Symbol(r.code)) {
                Some("Left") if pressed => {
                    mouse_state(registry, e, |m| m.left_held = true);
                    left_press(registry, e, p, cause);
                    true
                }
                Some("Left") => {
                    mouse_state(registry, e, |m| m.left_held = false);
                    left_release(registry, e, p, cause);
                    false
                }
                Some("Middle") if pressed => middle_press(registry, e, p, cause),
                Some("Right") if pressed => right_press(registry, e, p, at, cause),
                _ => false,
            }
        }
        INPUT_POINTER_MOVED => {
            motion(registry, e, p, r.buttons & 1 != 0, cause);
            false
        }
        _ => false,
    }
}

/// Whether the selection follows the pointer (Godot's `is_dragging_cursor`).
pub fn text_edit_is_dragging_cursor(registry: &Registry, e: Entity) -> bool {
    super::state(registry, e, |s| s.mouse.dragging_selection).unwrap_or(false)
}

/// The line and gutter under the pointer on text edit `e` (Godot's `get_hovered_gutter`).
pub fn text_edit_hovered_gutter(registry: &mut Registry, e: Entity) -> Option<(usize, usize)> {
    let (inside, p) = super::state(registry, e, |s| (s.mouse.inside, s.mouse.at))?;
    if inside {
        gutter_at(registry, e, p)
    } else {
        None
    }
}

/// The gutter under `p` (node units) of text edit `e` and its row's line (Godot's
/// `_get_hovered_gutter`).
fn gutter_at(registry: &mut Registry, e: Entity, p: [f32; 2]) -> Option<(usize, usize)> {
    let f = view::frame(registry, e)?;
    let mut left = f.margins[0].ceil();
    if p[0] > left + f.gutters {
        return None;
    }
    let (line, _) = view::text_edit_line_column_at(registry, e, p, false, true)?;
    for (i, g) in gutters(registry, e).iter().enumerate() {
        if g.flags & GUTTER_DRAW == 0 || g.width <= 0 {
            continue;
        }
        if p[0] >= left && p[0] < left + g.width as f32 {
            return Some((line, i));
        }
        left += g.width as f32;
    }
    None
}

fn left_press(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    super::keys::apply_ime(registry, e);
    let Some(f) = view::frame(registry, e) else {
        return;
    };
    if let Some((line, gutter)) = gutter_at(registry, e, p) {
        let mut ev = event(registry, "gutter_clicked", cause, e);
        ev.i = [line as i64, gutter as i64];
        emit(registry, ev, &[]);
        let shift = mods(registry) & MOD_SHIFT != 0;
        crate::widgets::code_edit::gutter_clicked(registry, e, line, gutter, shift, cause);
        return;
    }
    if p[0] < f.margins[0].ceil() + f.gutters {
        return;
    }
    if registry
        .get::<UiTextArea>(e)
        .is_some_and(|t| t.minimap_draw)
        && view::minimap_press(registry, e, p)
    {
        return;
    }
    let Some((line, col)) = at(registry, e, p) else {
        return;
    };
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let keys = mods(registry);
    let (shift, alt) = (keys & MOD_SHIFT != 0, keys & MOD_ALT != 0);
    let t = now(registry);
    let (double, triple) = super::with_area(registry, e, |_, _, s| {
        let m = &mut s.mouse;
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < CLICK_TOLERANCE;
        let double = t - m.last_click < DOUBLE_CLICK && near(p, m.click_at);
        let triple = !double && t - m.last_double < TRIPLE_CLICK && near(p, m.double_at);
        // A double click starts over, so the next press is a triple click.
        m.last_click = if double { f64::NEG_INFINITY } else { t };
        m.click_at = p;
        (double, triple)
    })
    .unwrap_or_default();
    let last_caret = edit_caused(registry, e, cause, |t, s| {
        let m = &mut s.mouse;
        let mut caret = t.caret_count() - 1;
        let (mut prev_line, mut prev_col) = (t.caret_line(caret), t.caret_column(caret));
        let over = t.selection_at_line_column(line, col, true, true);
        if triple {
            t.set_selection_mode(SelectionMode::Line);
            t.update_selection_mode_line(line, true);
            m.dragging_selection = true;
            m.last_double = f64::NEG_INFINITY;
            return Some(t.caret_count() - 1);
        }
        if double {
            t.set_selection_mode(SelectionMode::Word);
            t.update_selection_mode_word(line, col, true);
            m.dragging_selection = true;
            return Some(t.caret_count() - 1);
        }
        if alt {
            (prev_line, prev_col) = (line, col);
            if t.caret_count() > 1
                && let Some(clicked) = t.selection_at_line_column(line, col, true, false)
            {
                t.remove_caret(clicked);
                m.last_double = f64::NEG_INFINITY;
                return None;
            }
            if over.is_some() {
                return None;
            }
            caret = t.add_caret(line as i64, col as i64)?;
            m.last_double = f64::NEG_INFINITY;
        } else if !shift {
            if te.drag_and_drop && over.is_some() {
                t.set_selection_mode(SelectionMode::None);
                m.drag_attempt = over;
                m.last_double = f64::NEG_INFINITY;
                return None;
            }
            caret = 0;
            t.remove_secondary_carets();
            t.deselect(None);
        }
        t.push_current_op();
        t.set_caret_line(line as i64, -1, caret);
        t.set_caret_column(col as i64, caret);
        m.drag_attempt = None;
        let moved = (t.caret_line(caret), t.caret_column(caret)) != (prev_line, prev_col);
        if t.is_selecting_enabled() && shift && !t.has_selection(Some(caret)) && moved {
            let o = (prev_line as i64, prev_col as i64);
            t.select(o, (line as i64, col as i64), caret);
        }
        t.set_selection_mode(SelectionMode::Pointer);
        m.dragging_selection |= t.update_selection_mode_pointer(line, col, true);
        Some(t.caret_count() - 1)
    })
    .flatten();
    // A double click remembers when it happened for a triple click.
    if double {
        super::with_area(registry, e, |_, _, s| {
            (s.mouse.last_double, s.mouse.double_at) = (t, p);
        });
    }
    if double || triple {
        let text = super::text_edit_buffer(registry, e).map(|b| b.selected_text(None));
        set_primary(registry, &text.unwrap_or_default());
    }
    if let Some(c) = last_caret {
        view::adjust_viewport_to_caret(registry, e, c);
    }
    mouse_state(registry, e, |m| m.held_tick = t);
    drag_source(registry, e);
}

/// The selection follows the pointer in the current mode (Godot's `_update_selection_mode_*`).
fn follow(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    let Some((line, col)) = at(registry, e, p) else {
        return;
    };
    let mut primary = false;
    let caret = edit_caused(registry, e, cause, |t, s| {
        match t.selection_mode {
            SelectionMode::Pointer => {
                s.mouse.dragging_selection |= t.update_selection_mode_pointer(line, col, false);
            }
            SelectionMode::Word => {
                t.update_selection_mode_word(line, col, false);
                primary = true;
            }
            SelectionMode::Line => {
                t.update_selection_mode_line(line, false);
                primary = true;
            }
            _ => return None,
        }
        Some(t.caret_count() - 1)
    })
    .flatten();
    if let Some(c) = caret {
        view::adjust_viewport_to_caret(registry, e, c);
    }
    if primary {
        let text = super::text_edit_buffer(registry, e).map(|b| b.selected_text(None));
        set_primary(registry, &text.unwrap_or_default());
    }
}

fn left_release(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    if super::keys::has_ime(registry, e) {
        // Composing text ignores the release.
        return;
    }
    let drag_action = mouse_state(registry, e, |m| m.drag_action).unwrap_or(false);
    let attempt = mouse_state(registry, e, |m| m.drag_attempt).flatten();
    let pos = at(registry, e, p);
    edit_caused(registry, e, cause, |t, s| {
        if !drag_action
            && attempt.is_some()
            && let Some((line, col)) = pos
            && t.selection_at_line_column(line, col, true, true).is_some()
        {
            // Not a drag after all: the press places the caret.
            s.mouse.drag_attempt = None;
            t.remove_secondary_carets();
            t.deselect(None);
            t.set_caret_line(line as i64, -1, 0);
            t.set_caret_column(col as i64, 0);
        }
        s.mouse.dragging_selection = false;
        t.set_selection_mode(SelectionMode::None);
    });
    view::minimap_release(registry, e);
    if attempt.is_some() {
        view::adjust_viewport_to_caret(registry, e, 0);
    }
    let text = super::text_edit_buffer(registry, e).map(|b| b.selected_text(None));
    set_primary(registry, &text.unwrap_or_default());
    drag_source(registry, e);
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    if te.editable
        && te.virtual_keyboard
        && let Some(s) = services(registry)
    {
        s.show_virtual_keyboard(luna_platform::TextPurpose::Multiline);
    }
}

fn motion(registry: &mut Registry, e: Entity, p: [f32; 2], left: bool, cause: u32) {
    let dnd = dragging_text(registry);
    let ta = *registry.get::<UiTextArea>(e).unwrap();
    if left && !dnd {
        let dragging = mouse_state(registry, e, |m| m.dragging_selection).unwrap_or(false);
        let minimap = ta.minimap_draw && !dragging && view::minimap_motion(registry, e, p, true);
        if !minimap && !super::keys::has_ime(registry, e) {
            follow(registry, e, p, cause);
        }
    } else if ta.minimap_draw {
        view::minimap_motion(registry, e, p, false);
    }
    let hovered = gutter_at(registry, e, p);
    // Where dragged text would go.
    let target = registry
        .find_singleton(UI)
        .and_then(|s| registry.get::<UiDrag>(s))
        .is_some_and(|d| d.dragging && d.target == Some(e));
    let drop = if dnd && target {
        at(registry, e, p)
    } else {
        None
    };
    if drop.is_some() {
        super::keys::apply_ime(registry, e);
    }
    mouse_state(registry, e, |m| m.drop_caret = drop);
    cursor(registry, e, p, hovered);
}

/// Godot's `get_cursor_shape` at `p`: a pointing hand over a clickable gutter, an arrow over
/// the other gutters and the minimap, the I-beam elsewhere.
fn cursor(registry: &mut Registry, e: Entity, p: [f32; 2], hovered: Option<(usize, usize)>) {
    let Some(f) = view::frame(registry, e) else {
        return;
    };
    let dragging = mouse_state(registry, e, |m| m.dragging_selection).unwrap_or(false);
    let assisted = crate::widgets::code_edit_assist::cursor(registry, e, p);
    let shape = if let Some(shape) = assisted.filter(|_| !dragging) {
        shape
    } else if dragging {
        CURSOR_IBEAM
    } else if let Some((line, g)) = hovered {
        let clickable = gutters(registry, e)
            .get(g)
            .is_some_and(|g| g.flags & GUTTER_CLICKABLE != 0)
            || text_edit_line_gutter(registry, e, line, g).clickable;
        if clickable { CURSOR_POINTING_HAND } else { 0 }
    } else if p[0] < f.margins[0].ceil() + f.gutters
        || (f.minimap > 0.0 && p[0] > f.text_end() && p[0] <= f.text_end() + f.minimap)
    {
        0
    } else {
        CURSOR_IBEAM
    };
    if let Some(m) = registry.get::<UiMouse>(e).copied()
        && m.cursor != shape
    {
        registry.insert(e, (UiMouse { cursor: shape, ..m },));
    }
}

fn middle_press(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) -> bool {
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    if !te.middle_mouse_paste {
        return false;
    }
    super::keys::apply_ime(registry, e);
    paste_primary(registry, e, p, cause);
    true
}

/// Godot's `paste_primary_clipboard`: the primary selection goes in at the pointer (one
/// caret) or at every caret, and the node takes the focus. Nothing while read-only.
pub fn text_edit_paste_primary(registry: &mut Registry, e: Entity) {
    let Some(p) = super::state(registry, e, |s| s.mouse.at) else {
        return;
    };
    paste_primary(registry, e, p, crate::events::CAUSE_API);
}

fn paste_primary(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    if !registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable) {
        return;
    }
    let paste = services(registry).map_or(String::new(), |s| s.primary());
    let pos = at(registry, e, p);
    edit_caused(registry, e, cause, |t, _| {
        if t.caret_count() == 1
            && let Some((line, col)) = pos
        {
            t.deselect(None);
            t.set_caret_line(line as i64, -1, 0);
            t.set_caret_column(col as i64, 0);
        }
        if !paste.is_empty() {
            t.insert_text_at_caret(&paste, None);
        }
    });
    view::adjust_viewport_to_caret(registry, e, 0);
    let _ = input::focus_grab(registry, e, false, cause);
}

fn right_press(
    registry: &mut Registry,
    e: Entity,
    p: [f32; 2],
    screen: [f32; 2],
    cause: u32,
) -> bool {
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let ta = *registry.get::<UiTextArea>(e).unwrap();
    if !(te.context_menu || ta.caret_move_on_right_click) {
        return false;
    }
    super::keys::apply_ime(registry, e);
    cancel_text_drag(registry, e);
    let pos = at(registry, e, p);
    edit_caused(registry, e, cause, |t, _| {
        t.push_current_op();
        t.set_selection_mode(SelectionMode::None);
        if ta.caret_move_on_right_click
            && let Some((line, col)) = pos
            && t.selection_at_line_column(line, col, true, true).is_none()
        {
            t.deselect(None);
            t.remove_secondary_carets();
            t.set_caret_line(line as i64, -1, 0);
            t.set_caret_column(col as i64, 0);
        }
    });
    if te.context_menu {
        open_menu(registry, e, screen);
        let _ = input::focus_grab(registry, e, true, cause);
    }
    true
}

// Drag and drop.

fn dragging_text(registry: &Registry) -> bool {
    let kind = registry.symbol("text").map_or(u32::MAX, |s| s.0);
    registry
        .find_singleton(UI)
        .and_then(|s| registry.get::<UiDrag>(s))
        .is_some_and(|d| d.dragging && d.kind == kind)
}

/// Keeps text edit `e` a drag source of its selection while a press on it may start a drag,
/// and a drop target for text while editable.
fn drag_source(registry: &mut Registry, e: Entity) {
    let kind = registry.intern("text").0;
    let attempt = mouse_state(registry, e, |m| m.drag_attempt).flatten();
    let dragging_from = registry
        .find_singleton(UI)
        .and_then(|s| registry.get::<UiDrag>(s))
        .is_some_and(|d| d.dragging && d.source == Some(e));
    if attempt.is_some() {
        let text = super::text_edit_buffer(registry, e).map(|b| b.selected_text(None));
        let data = registry.register_blob(DRAG_DATA);
        registry.set_blob(e, data, text.unwrap_or_default().into_bytes());
        if registry.get::<UiDragSource>(e).is_none() {
            registry.insert(
                e,
                (UiDragSource {
                    preview: None,
                    kind,
                },),
            );
        }
    } else if registry.get::<UiDragSource>(e).is_some() && !dragging_from {
        registry.remove::<UiDragSource>(e);
    }
}

/// Before layout: drop targets follow `editable`, and the selection follows a held button
/// every few frames while the view scrolls.
pub(crate) fn tick(registry: &mut Registry, e: Entity) {
    let kind = registry.intern("text").0;
    let editable = registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable);
    if editable {
        let target = UiDropTarget {
            kinds: [kind, 0, 0, 0],
            area: [0.0; 4],
        };
        if registry.get::<UiDropTarget>(e) != Some(&target) {
            registry.insert(e, (target,));
        }
    } else if registry.get::<UiDropTarget>(e).is_some() {
        registry.remove::<UiDropTarget>(e);
    }
    let t = now(registry);
    let held = mouse_state(registry, e, |m| {
        let due = m.left_held && m.dragging_selection && t - m.held_tick >= HELD_STEP;
        if due {
            m.held_tick = t;
        }
        due.then_some(m.at)
    })
    .flatten();
    if let Some(p) = held {
        follow(registry, e, p, CAUSE_POINTER);
    }
}

/// Godot's `_cancel_drag_and_drop_text`: a key press, a caret move or an edit ends a pending
/// drag of text edit `e`'s selection.
pub(crate) fn cancel_text_drag(registry: &mut Registry, e: Entity) {
    let attempt = mouse_state(registry, e, |m| m.drag_attempt).flatten();
    if attempt.is_some() && registry.get::<UiDragSource>(e).is_some() {
        input::cancel_drag(registry);
    }
}

/// Applies the UI events of the frame that concern text edits: their context menus' choices,
/// text dropped on them, drags of their text beginning and ending.
pub(crate) fn react(registry: &mut Registry, cursor: &mut Option<EventCursor>) {
    let mut c = cursor.take().unwrap_or_else(|| events::cursor(registry));
    let read = events::read(registry, &mut c).unwrap_or_default();
    *cursor = Some(c);
    let name =
        |registry: &Registry, k: u32| registry.symbol_name(Symbol(k)).unwrap_or("").to_string();
    for (ev, payload) in read {
        let Some(src) = ev.source.filter(|&s| registry.contains(s)) else {
            continue;
        };
        match name(registry, ev.kind).as_str() {
            "id_pressed" => {
                let owner = registry.get::<UiWindow>(src).and_then(|w| w.owner);
                let area = owner.filter(|&o| {
                    registry.get::<UiTextArea>(o).is_some()
                        && registry
                            .get::<UiTextEdit>(o)
                            .is_some_and(|t| t.menu == Some(src))
                });
                if let Some(e) = area {
                    menu_option(registry, e, ev.i[0] as u32, ev.cause);
                }
            }
            "dropped" if registry.get::<UiTextArea>(src).is_some() => {
                let text = String::from_utf8_lossy(&payload).into_owned();
                let at_pos = [ev.f[0] as f32, ev.f[1] as f32];
                drop_text(registry, src, ev.other, &text, at_pos, ev.cause);
            }
            "mouse_exited" if registry.get::<UiTextArea>(src).is_some() => {
                mouse_state(registry, src, |m| m.inside = false);
            }
            "drag_begin" if registry.get::<UiTextArea>(src).is_some() => {
                edit_caused(registry, src, ev.cause, |t, s| {
                    t.set_selection_mode(SelectionMode::None);
                    s.mouse.dragging_selection = false;
                });
                view::minimap_release(registry, src);
            }
            "drag_end" if registry.get::<UiTextArea>(src).is_some() => {
                drag_ended(registry, src, ev.i[0] != 0, ev.cause);
            }
            _ => {}
        }
    }
    // Every text edit learns that a drag of text is going on (Godot's `drag_action`).
    let dnd = dragging_text(registry);
    for (e, _) in all::<UiTextArea>(registry) {
        mouse_state(registry, e, |m| {
            m.drag_action = dnd;
            if !dnd {
                m.drop_caret = None;
            }
        });
    }
}

/// Godot's `drop_data` on text edit `e` at `p` (node units; infinite: at the carets).
fn drop_text(
    registry: &mut Registry,
    e: Entity,
    from: Option<Entity>,
    s: &str,
    p: [f32; 2],
    cause: u32,
) {
    if !registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable) {
        return;
    }
    let pos = if p[0].is_finite() {
        at(registry, e, p)
    } else {
        None
    };
    let own = if from == Some(e) {
        mouse_state(registry, e, |m| m.drag_attempt).flatten()
    } else {
        None
    };
    let copy = command_held(registry);
    let dropped = edit_caused(registry, e, cause, |t, m| {
        m.mouse.drag_attempt = None;
        m.mouse.drop_caret = None;
        t.drop_text(s, pos, own, copy)
    });
    if dropped == Some(true) && pos.is_some() {
        let _ = input::focus_grab(registry, e, true, cause);
        view::adjust_viewport_to_caret(registry, e, 0);
    }
}

/// Godot's `NOTIFICATION_DRAG_END` on text edit `e`: its selection dropped elsewhere goes
/// (unless copied with Ctrl).
fn drag_ended(registry: &mut Registry, e: Entity, success: bool, cause: u32) {
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let copy = command_held(registry);
    edit_caused(registry, e, cause, |t, s| {
        if s.mouse.drag_attempt.is_some() && success {
            if te.editable && !copy {
                t.delete_selection(None);
            } else if te.deselect_on_focus_loss {
                t.deselect(None);
            }
        }
        s.mouse.drag_attempt = None;
        s.mouse.dragging_selection = false;
        s.mouse.drop_caret = None;
    });
    drag_source(registry, e);
}

// The context menu.

/// The context menu of text edit `e`, built on first use: a `popup_menu` it owns whose item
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
    let te = *registry.get::<UiTextEdit>(e)?;
    registry.insert(
        e,
        (UiTextEdit {
            menu: Some(m),
            ..te
        },),
    );
    Some(m)
}

/// Godot's `_update_context_menu` and the popup at `at` (screen units).
fn open_menu(registry: &mut Registry, e: Entity, at: [f32; 2]) {
    let Some(m) = menu(registry, e) else { return };
    let te = *registry.get::<UiTextEdit>(e).unwrap();
    let (undo, redo) = super::text_edit_buffer(registry, e)
        .map_or((false, false), |b| (b.has_undo(), b.has_redo()));
    for i in widgets::menu::menu_items(registry, m) {
        let Some(it) = registry.get_mut::<widgets::menu::UiMenuItem>(i) else {
            continue;
        };
        use crate::widgets::line_edit::{MENU_CUT, MENU_PASTE};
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

/// `ui_menu` on text edit `e`: its context menu opens at the main caret.
pub(crate) fn open_menu_at_caret(registry: &mut Registry, e: Entity) {
    if !registry
        .get::<UiTextEdit>(e)
        .is_some_and(|t| t.context_menu)
    {
        return;
    }
    view::adjust_viewport_to_caret(registry, e, 0);
    let Some(b) = super::text_edit_buffer(registry, e) else {
        return;
    };
    let (line, col) = (b.caret_line(0), b.caret_column(0));
    let r = view::text_edit_rect_at(registry, e, line, col);
    let p = if r[0] < 0.0 {
        [0.0, 0.0]
    } else {
        [r[0], r[1] + r[3]]
    };
    let [a, b2, c, d, tx, ty] = registry.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    open_menu(
        registry,
        e,
        [a * p[0] + c * p[1] + tx, b2 * p[0] + d * p[1] + ty],
    );
}

/// Runs context menu option `option` (`MENU_*`) on text edit `e` (Godot's `menu_option`).
pub fn text_edit_menu_option(registry: &mut Registry, e: Entity, option: u32) {
    menu_option(registry, e, option, crate::events::CAUSE_API);
}

fn menu_option(registry: &mut Registry, e: Entity, option: u32, cause: u32) {
    let editable = registry.get::<UiTextEdit>(e).is_some_and(|t| t.editable);
    match option {
        MENU_SELECT_ALL => {
            edit_caused(registry, e, cause, |t, _| t.select_all());
        }
        MENU_CLEAR if editable => {
            edit_caused(registry, e, cause, |t, _| t.clear());
        }
        MENU_UNDO => {
            edit_caused(registry, e, cause, |t, _| t.undo());
        }
        MENU_REDO => {
            edit_caused(registry, e, cause, |t, _| t.redo());
        }
        _ => super::keys::clipboard_option(registry, e, option, cause),
    }
}
