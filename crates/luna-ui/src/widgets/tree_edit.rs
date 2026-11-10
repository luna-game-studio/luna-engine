//! Tree editing (Godot's `edit_selected` and its popups): a cell's inline editor is a `popup`
//! window owned by the tree holding a line edit, a text edit (multi-line cells) or a line edit
//! over a slider (numeric ranges); an option range picks from a `popup_menu`. Both windows
//! carry `UiTreeEditor`, are made on first use and kept. Before each layout `react` applies
//! what their parts reported: a submitted line commits, a popup that closed other than by a
//! cancel commits, the slider writes the line, a picked option sets the value.

use luna_ecs::{Entity, EventCursor, Registry, Symbol, component};

use super::tree::*;
use super::{line_edit, menu, spin_box};
use crate::events;
use crate::widgets::range::UiRange;
use crate::*;

component! {
    /// An inline editor of a tree, on its window (a `popup`, or a `popup_menu` for options),
    /// written by `luna.ui`: its `tree`, the cell it edits (`item`, `column`), its parts (the
    /// `line` edit, the multi-line `text` edit, the `slider` of a numeric range; none for a
    /// menu), whether this edit was `committed`, and whether it was `placed` over the cell
    /// after its parts were measured.
    pub struct UiTreeEditor {
        pub tree: Option<Entity>,
        pub item: Option<Entity>,
        pub line: Option<Entity>,
        pub text: Option<Entity>,
        pub slider: Option<Entity>,
        pub column: i32,
        pub committed: bool,
        pub placed: bool,
    }
}

impl Default for UiTreeEditor {
    fn default() -> Self {
        UiTreeEditor {
            tree: None,
            item: None,
            line: None,
            text: None,
            slider: None,
            column: -1,
            committed: true,
            placed: true,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiTreeEditor>();
}

/// The editor windows of tree `t`: menus or not.
fn editors(registry: &Registry, t: Entity, menus: bool) -> Option<Entity> {
    let s = state(registry, t);
    let w = if menus { s.option_menu } else { s.editor };
    w.filter(|&w| registry.get::<UiTreeEditor>(w).is_some())
}

/// The inline editor window of tree `t` (its line, text or range editor), once it has one.
pub fn tree_editor(registry: &Registry, t: Entity) -> Option<Entity> {
    editors(registry, t, false)
}

/// The option menu of tree `t`, once it has one.
pub fn tree_option_menu(registry: &Registry, t: Entity) -> Option<Entity> {
    editors(registry, t, true)
}

fn editor(registry: &Registry, w: Entity) -> UiTreeEditor {
    registry.get::<UiTreeEditor>(w).copied().unwrap_or_default()
}

fn set_editor(registry: &mut Registry, w: Entity, ed: UiTreeEditor) {
    put(registry, w, ed);
}

fn set_shown(registry: &mut Registry, e: Entity, on: bool) {
    let c = registry.get::<UiCanvas>(e).copied().unwrap_or_default();
    put(registry, e, UiCanvas { visible: on, ..c });
}

/// The editor popup of tree `t`, made when it has none.
fn editor_popup(registry: &mut Registry, t: Entity) -> Entity {
    if let Some(w) = tree_editor(registry, t) {
        return w;
    }
    let w = spawn(registry, "popup", None).expect("a popup is a kind");
    registry.get_mut::<UiWindow>(w).unwrap().owner = Some(t);
    let vb = spawn(registry, "vbox", Some(w)).expect("a vbox is a kind");
    registry.get_mut::<UiBox>(vb).unwrap().separation = 0;
    let _ = set_anchors_preset(registry, vb, LayoutPreset::FullRect, false);
    let mut part = |kind: &str| {
        let p = spawn(registry, kind, Some(vb)).expect("an editor part is a kind");
        let _ = set_size_flags(registry, p, 1, SIZE_FILL | SIZE_EXPAND);
        p
    };
    let line = part("line_edit");
    let text = part("text_edit");
    let slider = part("hslider");
    let ed = UiTreeEditor {
        tree: Some(t),
        line: Some(line),
        text: Some(text),
        slider: Some(slider),
        ..UiTreeEditor::default()
    };
    registry.insert(w, (ed,));
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            editor: Some(w),
            ..s
        },
    );
    w
}

/// The rect in the screen's units of tree-space rect `r` of tree `t`.
fn to_screen(registry: &Registry, t: Entity, r: [f32; 4]) -> [f32; 4] {
    let [a, b, c, d, x, y] = registry.get::<UiGlobal>(t).map_or(IDENTITY, |g| g.xform);
    let p = [a * r[0] + c * r[1] + x, b * r[0] + d * r[1] + y];
    [p[0], p[1], r[2] * a.hypot(b), r[3] * c.hypot(d)]
}

fn measured_height(registry: &Registry, e: Option<Entity>) -> f32 {
    e.filter(|&e| registry.get::<UiCanvas>(e).is_some_and(|c| c.visible))
        .and_then(|e| registry.get::<UiMeasure>(e))
        .map_or(0.0, |m| m.min[1])
}

/// Where editor `ed` goes, in the screen's units (Godot's popup rect): over the cell less its
/// icon, the slider below the line, centred on the row where the line is taller; a multi-line
/// editor covers the whole cell.
fn editor_rect(registry: &Registry, ed: &UiTreeEditor) -> Option<[f32; 4]> {
    let (t, e) = (ed.tree?, ed.item?);
    let multi = ed
        .text
        .is_some_and(|x| registry.get::<UiCanvas>(x).is_some_and(|c| c.visible));
    let col = ed.column.max(0) as usize;
    let r = super::tree_view::cell_editor_rect(registry, t, e, col, multi)?;
    if multi {
        return Some(to_screen(registry, t, r));
    }
    let slider_h = measured_height(registry, ed.slider);
    let line_h = measured_height(registry, ed.line);
    let ofs = ((line_h.max(r[3] - slider_h) - r[3]) / 2.0).floor();
    Some(to_screen(
        registry,
        t,
        [r[0], r[1] - ofs, r[2], r[3] + slider_h],
    ))
}

/// Opens the editor of cell `col` of item `e` in tree `t` for `cell` (a string or numeric range
/// cell; Godot's `edit_selected` past its other modes): the cell's text (or value) selected in
/// a line edit, a multi-line cell's in a text edit, a numeric range's with a slider.
pub(crate) fn open(registry: &mut Registry, t: Entity, e: Entity, col: usize, cell: &UiTreeCell) {
    let w = editor_popup(registry, t);
    let ed = editor(registry, w);
    let (line, text, slider) = (ed.line.unwrap(), ed.text.unwrap(), ed.slider.unwrap());
    let range = cell.mode == CELL_MODE_RANGE;
    let multi = cell.mode == CELL_MODE_STRING && cell.edit_multiline;
    let value = if range {
        spin_box::num(cell.value, spin_box::range_step_decimals(cell.step))
    } else {
        item_text(registry, e, col as i32).unwrap_or_default()
    };
    set_shown(registry, line, !multi);
    set_shown(registry, text, multi);
    set_shown(registry, slider, range);
    if range {
        let r = registry.get::<UiRange>(slider).copied().unwrap_or_default();
        let r = UiRange {
            min: cell.min,
            max: cell.max,
            step: cell.step,
            value: cell.value,
            ..r
        };
        put(registry, slider, r);
    }
    let field = if multi { text } else { line };
    text::set_text(registry, field, &value);
    let ed = UiTreeEditor {
        item: Some(e),
        column: col as i32,
        committed: false,
        placed: false,
        ..ed
    };
    set_editor(registry, w, ed);
    let rect = editor_rect(registry, &ed).unwrap_or([0.0; 4]);
    let _ = popup(registry, w, rect);
    let _ = grab_focus(registry, field);
    if !multi {
        line_edit::select_all(registry, line);
    }
}

/// Opens the option menu of range cell `col` of item `e` in tree `t` below the cell, one item
/// per option of its text with the option's id.
pub(crate) fn open_menu(registry: &mut Registry, t: Entity, e: Entity, col: usize) {
    let m = match tree_option_menu(registry, t) {
        Some(m) => m,
        None => {
            let m = spawn(registry, "popup_menu", None).expect("a popup menu is a kind");
            registry.get_mut::<UiWindow>(m).unwrap().owner = Some(t);
            registry.get_mut::<menu::UiMenu>(m).unwrap().shrink_width = false;
            let ed = UiTreeEditor {
                tree: Some(t),
                ..UiTreeEditor::default()
            };
            registry.insert(m, (ed,));
            let s = state(registry, t);
            put(
                registry,
                t,
                UiTreeState {
                    option_menu: Some(m),
                    ..s
                },
            );
            m
        }
    };
    let _ = menu::clear_menu(registry, m);
    let text = item_text(registry, e, col as i32).unwrap_or_default();
    for (label, id) in options(&text) {
        let _ = menu::add_item(registry, m, &label, id as i64);
    }
    let ed = UiTreeEditor {
        item: Some(e),
        column: col as i32,
        committed: false,
        ..editor(registry, m)
    };
    set_editor(registry, m, ed);
    let r = super::tree_view::cell_editor_rect(registry, t, e, col, true).unwrap_or([0.0; 4]);
    let r = to_screen(registry, t, r);
    let w = registry.get_mut::<UiWindow>(m).unwrap();
    w.position = [r[0], r[1] + r[3]];
    w.size = [r[2], 0.0];
    let _ = menu::open_menu(registry, m, Some(r[2]));
}

/// Godot's `custom_popup_edited` for custom cell `col` of item `e`: the tree reports the cell
/// (`i0` its column, `i1` 1 when the press was on its arrow) and its rect in the screen's units
/// (`f0`..`f3`, Godot's `get_custom_popup_rect`), where the game shows its own popup.
pub(crate) fn custom_popup(
    registry: &mut Registry,
    t: Entity,
    e: Entity,
    col: usize,
    arrow: bool,
    cause: u32,
) {
    let r = super::tree_view::cell_editor_rect(registry, t, e, col, true).unwrap_or([0.0; 4]);
    let r = to_screen(registry, t, r);
    let mut ev = events::event(registry, "custom_popup_edited", cause, t);
    ev.item = Some(e);
    ev.i = [col as i64, arrow as i64];
    ev.f = r.map(f64::from);
    events::emit(registry, ev, &[]);
}

/// Hides tree `t`'s shown editor at once (Godot hides it on a selection change, a scroll and
/// when the tree hides); it commits only when it was already closing other than by a cancel.
pub(crate) fn hide(registry: &mut Registry, t: Entity) {
    if let Some(w) = tree_editor(registry, t).filter(|&w| is_shown(registry, w)) {
        let _ = hide_window(registry, w);
    }
}

/// Godot's `_line_editor_submit` and `_apply_multiline_edit`: writes the editor's text into
/// its cell (a range's value snapped to its step and clamped), hides it, gives the focus back
/// to the tree and emits `item_edited`.
fn commit(registry: &mut Registry, w: Entity, cause: u32) {
    let ed = editor(registry, w);
    if ed.committed {
        return;
    }
    set_editor(
        registry,
        w,
        UiTreeEditor {
            committed: true,
            ..ed
        },
    );
    if is_shown(registry, w) {
        let _ = hide_window(registry, w);
    }
    let (Some(t), Some(e)) = (ed.tree, ed.item) else {
        return;
    };
    if !registry.contains(e) || item_tree(registry, e) != Some(t) {
        return;
    }
    let col = ed.column;
    let Ok(cell) = item_cell(registry, e, col) else {
        return;
    };
    let multi = ed
        .text
        .is_some_and(|x| registry.get::<UiCanvas>(x).is_some_and(|c| c.visible));
    let field = if multi { ed.text } else { ed.line };
    let s = field.map(|f| text::text(registry, f)).unwrap_or_default();
    match cell.mode {
        CELL_MODE_STRING => {
            let _ = set_item_text(registry, e, col, &s);
        }
        CELL_MODE_RANGE => {
            let mut v = s.trim().parse::<f64>().unwrap_or(0.0);
            if cell.step > 0.0 {
                v = (v / cell.step + 0.5).floor() * cell.step;
            }
            let v = v.max(cell.min).min(cell.max);
            let _ = set_item_cell(registry, e, col, UiTreeCell { value: v, ..cell });
        }
        _ => return,
    }
    let _ = grab_focus(registry, t);
    emit(
        registry,
        t,
        "item_edited",
        cause,
        Some(e),
        [col as i64, 0],
        [0.0; 2],
    );
}

/// A key record for focus owner `owner`: in a shown multi-line editor `ui_text_newline_blank`
/// is used up and `ui_text_newline` commits (Godot's `_text_editor_gui_input`).
/// `matches(name)` tells whether the record is that action. Returns whether it took the record.
pub(crate) fn key(
    registry: &mut Registry,
    owner: Entity,
    r: &luna_platform_module::InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    if r.kind != luna_platform_module::INPUT_KEY
        || r.flags & luna_platform_module::INPUT_PRESSED == 0
    {
        return false;
    }
    let w = tree::parent(registry, owner).and_then(|v| tree::parent(registry, v));
    let Some(w) = w.filter(|&w| editor(registry, w).text == Some(owner)) else {
        return false;
    };
    if !is_shown(registry, w) || editor(registry, w).committed {
        return false;
    }
    if matches(registry, "ui_text_newline_blank") {
        return true;
    }
    if matches(registry, "ui_text_newline") {
        commit(registry, w, events::CAUSE_KEY);
        return true;
    }
    false
}

/// The events cursor of tree editors, while `luna.ui` runs.
pub(crate) static TREE_EDIT_EVENTS: luna_app::Slot<TreeEditEvents> = luna_app::Slot::new();

/// The events cursor of tree editors.
pub(crate) struct TreeEditEvents(EventCursor);

/// Applies what the editors' parts reported since the last call.
pub(crate) fn react(registry: &mut Registry) {
    let mut cursor = match TREE_EDIT_EVENTS.take(registry) {
        Some(TreeEditEvents(c)) => c,
        None => events::cursor(registry),
    };
    let read = events::read(registry, &mut cursor).unwrap_or_default();
    TREE_EDIT_EVENTS.put(registry, TreeEditEvents(cursor));
    let mut eds = all::<UiTreeEditor>(registry);
    eds.retain(|&(w, ed)| {
        let live = ed.tree.is_some_and(|t| registry.contains(t));
        if !live {
            registry.despawn(w);
        }
        live
    });
    if eds.is_empty() {
        return;
    }
    for (ev, _) in read {
        let Some(src) = ev.source.filter(|&s| registry.contains(s)) else {
            continue;
        };
        let kind = registry
            .symbol_name(Symbol(ev.kind))
            .unwrap_or("")
            .to_string();
        let part_of = |_: &Registry, f: fn(&UiTreeEditor) -> Option<Entity>| {
            eds.iter().find(|(_, ed)| f(ed) == Some(src)).map(|x| x.0)
        };
        match kind.as_str() {
            "text_submitted" => {
                if let Some(w) = part_of(registry, |ed| ed.line) {
                    commit(registry, w, ev.cause);
                }
            }
            // A popup shown again since is a new edit.
            "popup_hidden"
                if registry.get::<UiTreeEditor>(src).is_some() && !is_shown(registry, src) =>
            {
                let reason = window_state(registry, src).hide_reason;
                if !menu::is_menu(registry, src) && reason != HIDE_REASON_CANCELED {
                    commit(registry, src, ev.cause);
                }
            }
            "value_changed" => {
                if let Some(w) = part_of(registry, |ed| ed.slider) {
                    let ed = editor(registry, w);
                    let step = registry.get::<UiRange>(src).map_or(1.0, |r| r.step);
                    let v = registry.get::<UiRange>(src).map_or(0.0, |r| r.value);
                    let s = spin_box::num(v, spin_box::range_step_decimals(step));
                    if let Some(l) = ed.line {
                        text::set_text(registry, l, &s);
                    }
                }
            }
            "id_pressed" if registry.get::<UiTreeEditor>(src).is_some() => {
                let ed = editor(registry, src);
                let (Some(t), Some(e)) = (ed.tree, ed.item) else {
                    continue;
                };
                if let Ok(cell) = item_cell(registry, e, ed.column) {
                    let value = ev.i[0] as f64;
                    let _ = set_item_cell(registry, e, ed.column, UiTreeCell { value, ..cell });
                    let i = [ed.column as i64, 0];
                    emit(registry, t, "item_edited", ev.cause, Some(e), i, [0.0; 2]);
                }
            }
            _ => {}
        }
    }
}

/// After layout: puts a newly opened editor over its cell now that its parts are measured.
pub(crate) fn place(registry: &mut Registry, t: Entity) {
    let Some(w) = tree_editor(registry, t).filter(|&w| is_shown(registry, w)) else {
        return;
    };
    let ed = editor(registry, w);
    if ed.placed {
        return;
    }
    set_editor(registry, w, UiTreeEditor { placed: true, ..ed });
    if let Some(r) = editor_rect(registry, &ed) {
        let win = registry.get_mut::<UiWindow>(w).unwrap();
        win.position = [r[0], r[1]];
        win.size = [r[2], r[3]];
    }
}
