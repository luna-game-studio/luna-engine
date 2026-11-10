//! What a code edit offers while code is typed (Godot's CodeEdit completion, code hint, symbol
//! lookup and line length guidelines), as Registry data instead of callbacks.
//!
//! Completion: a code edit with `UiCodeEdit::code_completion` emits `code_completion_requested`
//! when asked (Ctrl+Space, or the `completion` entry of `luna.ui.code_edit.v1`); any module
//! answers by writing the candidates to the node's `luna-ui::completion_options` blob, which
//! `luna.ui` takes on the next frame (Godot's `update_code_completion_options`). It filters and
//! orders them by the text before the caret with Godot's rules, shows the popup over the text
//! (keys, wheel and clicks choose; Tab or Enter inserts, Shift replaces), and publishes the
//! options shown as the `luna-ui::completion_shown` blob and the selected one as
//! `UiCodeEdit::completion_selected`.
//!
//! Code hint: any module writes the `luna-ui::code_hint` blob (U+FFFF pairs mark the current
//! parameter); the hint box shows above or below the caret's line and goes on Escape, a click,
//! `)` and caret moves up, down or to a line's ends.
//!
//! Symbol lookup: with `symbol_lookup_on_click`, Ctrl (Command on Apple systems) over a word
//! emits `symbol_validate` (the word, `i0` line, `i1` column); a module confirming it writes it
//! to the `luna-ui::lookup_word` blob, which underlines it and makes the pointer a hand, and a
//! Ctrl-click then emits `symbol_lookup`. With `symbol_tooltip_on_hover`, the pointer resting
//! on a word for half a second emits `symbol_hovered`.
//!
//! Guidelines: the `luna-ui::line_length_guidelines` blob (little-endian `u32` columns) draws a
//! vertical line at each column, the first in `line_length_guideline_color`.
//!
//! Screen readers: the open popup's options are [`UiCompletionOption`] entities under the
//! popup part, read as a list box the code edit controls with the selected option as its
//! active descendant; the code hint is the code edit's description.

use std::hash::{Hash, Hasher};

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform::accesskit::{Action, Node, Role};
use luna_platform::{InputEvent as Device, KeyInput};
use luna_platform_module::{
    INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_WHEEL, InputEvent,
};
use luna_text::{Completion, CompletionOption, MultilineBuffer, SEARCH_MATCH_CASE};

use super::code_edit::UiCodeEdit;
use super::label::GlyphDraw;
use super::text_edit::draw::{UiTextEditPaint, push_glyphs, shape_str};
use super::text_edit::view::{self, Frame, ShownRow};
use super::text_edit::{self, edit_caused, with_area};
use crate::draw::DrawList;
use crate::events::{emit, event};
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, StyleBox, value,
};
use crate::text::LabelStyle;
use crate::*;

/// Blob a module answers `code_completion_requested` with (UTF-8), taken by `luna.ui` on the
/// next frame: a candidate per line, fields split by tabs: `COMPLETION_KIND_*`,
/// `COMPLETION_LOCATION_*` (lower is closer), the text shown, the text inserted, and
/// optionally the text colour (`R G B A`), an icon texture (entity bits) and a colour value
/// shown as a swatch (`R G B A`).
pub const COMPLETION_OPTIONS_BLOB: &str = "luna-ui::completion_options";
/// Blob of the completion options shown (as [`COMPLETION_OPTIONS_BLOB`], best first), written
/// by `luna.ui`; missing while the completion is closed.
pub const COMPLETION_SHOWN_BLOB: &str = "luna-ui::completion_shown";
/// Blob of the chars after which a code edit completes (UTF-8, Godot's
/// `code_completion_prefixes`). Missing: none.
pub const COMPLETION_PREFIXES_BLOB: &str = "luna-ui::completion_prefixes";
/// Blob of a code edit's code hint (UTF-8; lines split by `\n`, U+FFFF before and after the
/// part to underline). Missing: none.
pub const CODE_HINT_BLOB: &str = "luna-ui::code_hint";
/// Blob of the symbol under the pointer a module confirmed after `symbol_validate` (UTF-8).
pub const LOOKUP_WORD_BLOB: &str = "luna-ui::lookup_word";
/// Blob of a code edit's line length guidelines: little-endian `u32` columns.
pub const GUIDELINES_BLOB: &str = "luna-ui::line_length_guidelines";
/// The part of a code edit drawing its completion popup and code hint over the text.
pub const COMPLETION_PART: &str = "completion";

component! {
    /// An option of an open completion popup for a screen reader, written by `luna.ui`: a
    /// plain entity (no UI node) under the code edit's popup part, its text the `luna-ui::text`
    /// blob, `index` its place among the options shown, `selected` whether it is the selected
    /// one.
    #[derive(Default)]
    pub struct UiCompletionOption { pub index: u32, pub selected: bool }
}

/// Seconds the pointer rests on a symbol before `symbol_hovered` (Godot's tooltip timer).
const HOVER_DELAY: f64 = 0.5;
/// Seconds within which a second press on the popup is a double click.
const DOUBLE_CLICK: f64 = 0.5;

/// What an offered option shows besides its text.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    color: [f32; 4],
    icon: Option<Entity>,
    value: Option<[f32; 4]>,
}

/// A code edit's completion, popup and lookup state (module memory).
#[derive(Default)]
pub(crate) struct Assist {
    completion: Completion,
    looks: Vec<Look>,
    /// The last request was forced (Ctrl+Space).
    forced: bool,
    /// The option a click centred the popup on (Godot's `code_completion_force_item_center`).
    center: Option<usize>,
    drag: bool,
    scroll_pressed: bool,
    scroll_hovered: bool,
    last_click: Option<(f64, [f32; 2])>,
    /// The word last sent with `symbol_validate`.
    pending: String,
    /// Where the pointer rests and since when, until `symbol_hovered`.
    hover: Option<((usize, usize), String, f64)>,
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiCompletionOption>();
    for name in [
        COMPLETION_OPTIONS_BLOB,
        COMPLETION_SHOWN_BLOB,
        COMPLETION_PREFIXES_BLOB,
        CODE_HINT_BLOB,
        LOOKUP_WORD_BLOB,
        GUIDELINES_BLOB,
    ] {
        registry.register_blob(name);
    }
}

fn blob(registry: &Registry, e: Entity, name: &str) -> Option<Vec<u8>> {
    let id = registry.blob_id(name)?;
    registry.blob(e, id).map(<[u8]>::to_vec)
}

fn text_blob(registry: &Registry, e: Entity, name: &str) -> String {
    String::from_utf8_lossy(&blob(registry, e, name).unwrap_or_default()).into_owned()
}

/// Writes blob `name` of `e`, or removes it when `bytes` is empty, if that changes it.
fn put_blob(registry: &mut Registry, e: Entity, name: &str, bytes: &[u8]) {
    let id = registry.register_blob(name);
    match (registry.blob(e, id), bytes.is_empty()) {
        (None, true) => {}
        (Some(_), true) => {
            registry.remove_blob(e, id);
        }
        (old, false) if old != Some(bytes) => {
            registry.set_blob(e, id, bytes.to_vec());
        }
        _ => {}
    }
}

fn rgba(s: &str) -> Option<[f32; 4]> {
    let v: Vec<f32> = s
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect();
    (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]])
}

/// The candidates of a [`COMPLETION_OPTIONS_BLOB`].
fn parse(text: &str) -> (Vec<CompletionOption>, Vec<Look>) {
    let (mut options, mut looks) = (Vec::new(), Vec::new());
    for line in text.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let field = |i: usize| f.get(i).copied().unwrap_or("");
        options.push(CompletionOption {
            kind: field(0)
                .trim()
                .parse()
                .unwrap_or(luna_text::COMPLETION_KIND_PLAIN_TEXT),
            location: (field(1).trim().parse()).unwrap_or(luna_text::COMPLETION_LOCATION_OTHER),
            display: field(2).into(),
            insert: field(3).into(),
            ..CompletionOption::default()
        });
        looks.push(Look {
            color: rgba(field(4)).unwrap_or([1.0; 4]),
            icon: field(5).trim().parse().ok().and_then(Entity::from_bits),
            value: rgba(field(6)),
        });
    }
    (options, looks)
}

/// `options` in [`COMPLETION_OPTIONS_BLOB`] form.
fn serialize(options: &[CompletionOption], looks: &[Look]) -> String {
    let rgba = |c: [f32; 4]| format!("{} {} {} {}", c[0], c[1], c[2], c[3]);
    let mut out = String::new();
    for o in options {
        let l = looks.get(o.source).copied().unwrap_or(Look {
            color: [1.0; 4],
            icon: None,
            value: None,
        });
        let icon = l.icon.map_or(String::new(), |i| i.to_bits().to_string());
        let value = l.value.map_or(String::new(), rgba);
        let (k, at, d, i) = (o.kind, o.location, &o.display, &o.insert);
        out += &format!("{k}\t{at}\t{d}\t{i}\t{}\t{icon}\t{value}\n", rgba(l.color));
    }
    out
}

fn assist<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut MultilineBuffer, &mut Assist) -> R,
) -> Option<R> {
    with_area(registry, e, |_, b, s| f(b, &mut s.code.assist))
}

fn read<R>(registry: &Registry, e: Entity, f: impl FnOnce(&Assist) -> R) -> Option<R> {
    text_edit::state(registry, e, |s| f(&s.code.assist))
}

fn code(registry: &Registry, e: Entity) -> Option<UiCodeEdit> {
    registry.get::<UiCodeEdit>(e).copied()
}

/// The completion prefixes of `e`.
fn prefixes(registry: &Registry, e: Entity) -> Vec<char> {
    text_blob(registry, e, COMPLETION_PREFIXES_BLOB)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Writes code edit `e`'s completion outputs: the selected option and the options shown.
fn publish(registry: &mut Registry, e: Entity) {
    let Some((selected, shown, names)) = read(registry, e, |a| {
        let c = &a.completion;
        let sel = c.selected_index().map_or(-1, |i| i as i32);
        if !c.active {
            return (sel, String::new(), Vec::new());
        }
        let names = c.options.iter().map(|o| o.display.clone()).collect();
        (sel, serialize(&c.options, &a.looks), names)
    }) else {
        return;
    };
    reader_options(registry, e, &names, selected);
    if let Some(ce) = code(registry, e).filter(|c| c.completion_selected != selected) {
        registry.insert(
            e,
            (UiCodeEdit {
                completion_selected: selected,
                ..ce
            },),
        );
    }
    put_blob(registry, e, COMPLETION_SHOWN_BLOB, shown.as_bytes());
}

/// Keeps one [`UiCompletionOption`] entity per option `names` shows under code edit `e`'s
/// popup part, writing only what changed.
fn reader_options(registry: &mut Registry, e: Entity, names: &[String], selected: i32) {
    let Some(p) = view::part(registry, e, COMPLETION_PART) else {
        return;
    };
    let mut have = options_of(registry, p);
    // A new count changes every option's place in the set (and the part's children).
    let resized = have.len() != names.len();
    for gone in have.split_off(names.len().min(have.len())) {
        registry.despawn(gone);
    }
    for (i, name) in names.iter().enumerate() {
        let o = match have.get(i) {
            Some(&o) => o,
            None => {
                let o = registry.spawn((UiCompletionOption::default(),));
                registry
                    .attach(o, p, None)
                    .expect("the popup part holds options");
                o
            }
        };
        let want = UiCompletionOption {
            index: i as u32,
            selected: i as i32 == selected,
        };
        if resized || registry.get::<UiCompletionOption>(o) != Some(&want) {
            registry.insert(o, (want,));
        }
        put_blob(registry, o, crate::text::TEXT_BLOB, name.as_bytes());
    }
}

/// The option entities under popup part `p`, in order.
fn options_of(registry: &Registry, p: Entity) -> Vec<Entity> {
    let kids = registry.children(p);
    kids.filter(|&c| registry.get::<UiCompletionOption>(c).is_some())
        .collect()
}

/// A code edit for a reader, after its text area: while completion is open its popup part is
/// a child it controls and the selected option its active descendant; the code hint, without
/// its parameter marks, is its description.
pub(crate) fn describe_editor(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    if let Some(p) = view::part(registry, e, COMPLETION_PART) {
        let options = options_of(registry, p);
        if !options.is_empty() {
            n.push_child(a11y::node_id(p));
            n.push_controlled(a11y::node_id(p));
            let sel = options.iter().find(|&&o| {
                registry
                    .get::<UiCompletionOption>(o)
                    .is_some_and(|o| o.selected)
            });
            if let Some(&o) = sel {
                n.set_active_descendant(a11y::node_id(o));
            }
        }
    }
    let hint = text_blob(registry, e, CODE_HINT_BLOB).replace('\u{ffff}', "");
    if !hint.is_empty() {
        n.set_description(hint);
    }
    true
}

/// A code edit's popup part for a reader: a list box of its options.
pub(crate) fn describe_popup(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    if !is_popup(registry, e) {
        return false;
    }
    n.set_role(Role::ListBox);
    n.set_children(
        (options_of(registry, e).into_iter())
            .map(a11y::node_id)
            .collect::<Vec<_>>(),
    );
    true
}

/// A completion option for a reader: its text, place and selection; click accepts it, focus
/// selects it. Options have no bounds of their own.
pub(crate) fn describe_option(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(o) = registry.get::<UiCompletionOption>(e) else {
        return false;
    };
    n.set_role(Role::ListBoxOption);
    n.clear_bounds();
    n.set_label(text_blob(registry, e, crate::text::TEXT_BLOB));
    n.set_selected(o.selected);
    n.set_position_in_set(o.index as usize + 1);
    let count = registry
        .parent(e)
        .map_or(0, |p| options_of(registry, p).len());
    n.set_size_of_set(count);
    n.add_action(Action::Click);
    n.add_action(Action::Focus);
    true
}

/// The code edit whose completion option `e` is.
pub(crate) fn option_owner(registry: &Registry, e: Entity) -> Option<Entity> {
    registry.get::<UiCompletionOption>(e)?;
    owner(registry, registry.parent(e)?)
}

/// A reader's `action` on completion option `o` of code edit `e`: `focus` selects it,
/// `click` selects and accepts it.
pub(crate) fn act(registry: &mut Registry, e: Entity, o: Entity, action: &str, cause: u32) {
    let Some(i) = registry
        .get::<UiCompletionOption>(o)
        .map(|o| o.index as usize)
    else {
        return;
    };
    if matches!(action, "focus" | "click") && select(registry, e, i) && action == "click" {
        confirm(registry, e, false, cause);
    }
}

/// Godot's `request_code_completion`: emits `code_completion_requested` when code edit `e`
/// completes at its caret (always when `force`, unless the shown options are all paths or
/// signals).
pub(crate) fn request(registry: &mut Registry, e: Entity, force: bool, cause: u32) {
    let prefixes = prefixes(registry, e);
    let asks = assist(registry, e, |b, a| {
        a.completion.prefixes = prefixes;
        let asks = a.completion.should_request(b, force);
        if asks {
            a.forced = force;
        }
        asks
    });
    if asks == Some(true) {
        let ev = event(registry, "code_completion_requested", cause, e);
        emit(registry, ev, &[]);
    }
}

/// Godot's `confirm_code_completion`: the selected option into code edit `e`'s text, asking
/// again when it ends with a prefix.
pub(crate) fn confirm(registry: &mut Registry, e: Entity, replace: bool, cause: u32) {
    let last = edit_caused(registry, e, cause, |t, s| {
        let c = &mut s.code.assist.completion;
        t.confirm_completion(c, replace)
    })
    .flatten();
    view::adjust_viewport_to_caret(registry, e, 0);
    if last.is_some_and(|c| prefixes(registry, e).contains(&c)) {
        request(registry, e, false, cause);
    }
    publish(registry, e);
}

/// Closes code edit `e`'s completion (Godot's `cancel_code_completion`).
pub(crate) fn cancel(registry: &mut Registry, e: Entity) {
    let open = read(registry, e, |a| a.completion.active).unwrap_or(false);
    if open {
        assist(registry, e, |_, a| {
            a.completion.cancel();
            a.drag = false;
        });
        publish(registry, e);
    }
}

/// Selects option `i` of code edit `e`'s open completion; false past the last (nothing while
/// closed counts as done).
pub(crate) fn select(registry: &mut Registry, e: Entity, i: usize) -> bool {
    let ok = assist(registry, e, |_, a| {
        let c = &mut a.completion;
        a.center = None;
        !c.active || c.select(i)
    });
    publish(registry, e);
    ok == Some(true)
}

/// Filters code edit `e`'s candidates again for the text now before the caret.
fn refilter(registry: &mut Registry, e: Entity) {
    let prefixes = prefixes(registry, e);
    assist(registry, e, |b, a| {
        a.completion.prefixes = prefixes;
        a.completion.filter(b);
    });
    publish(registry, e);
}

fn clear_hint(registry: &mut Registry, e: Entity) {
    put_blob(registry, e, CODE_HINT_BLOB, &[]);
}

/// Each frame for code edit `e`: its popup part, the candidates a module wrote, and the
/// hover timer.
pub(crate) fn tick(registry: &mut Registry, e: Entity) {
    part(registry, e);
    if let Some(bytes) = blob(registry, e, COMPLETION_OPTIONS_BLOB) {
        let id = registry.register_blob(COMPLETION_OPTIONS_BLOB);
        registry.remove_blob(e, id);
        let (options, looks) = parse(&String::from_utf8_lossy(&bytes));
        let prefixes = prefixes(registry, e);
        assist(registry, e, |b, a| {
            a.looks = looks;
            a.completion.prefixes = prefixes;
            a.center = None;
            let forced = a.forced;
            a.completion.update(b, options, forced);
        });
        publish(registry, e);
    }
    let hovered = read(registry, e, |a| a.hover.clone()).flatten();
    if let Some(((line, col), word, since)) = hovered
        && text_edit::now(registry) - since >= HOVER_DELAY
    {
        assist(registry, e, |_, a| a.hover = None);
        let held = registry
            .find_singleton(luna_platform_module::PLATFORM)
            .and_then(|p| registry.get::<luna_platform_module::PointerState>(p))
            .is_some_and(|p| p.buttons != 0);
        if !word.is_empty() && !held {
            let mut ev = event(registry, "symbol_hovered", crate::events::CAUSE_POINTER, e);
            ev.i = [line as i64, col as i64];
            emit(registry, ev, word.as_bytes());
        }
    }
}

// Keys.

/// A popup selection move: (selected, options, visible lines) to the new selection.
type Step = fn(usize, usize, usize) -> usize;
/// A text edit the popup refilters after.
type Edit = fn(&mut luna_text::MultilineEdit);

/// A key on focused code edit `e` before its text edit sees it (Godot's CodeEdit
/// `gui_input`): `Some` when the code edit decided (taking it or not), `None` to go on.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    ev: &Device,
    k: &KeyInput,
    pressed: bool,
    apple: bool,
    cause: u32,
) -> Option<bool> {
    let ce = code(registry, e)?;
    let name = luna_platform::key_name(&k.key);
    let command = if apple { "Meta" } else { "Control" };
    if name == command || (name == "Super" && apple) {
        if ce.symbol_lookup_on_click {
            let at = text_edit::state(registry, e, |s| s.mouse.at).unwrap_or([-1.0; 2]);
            if pressed && !text_edit::text_edit_is_dragging_cursor(registry, e) {
                lookup(registry, e, at, cause);
            } else {
                unlook(registry, e);
            }
        }
        return Some(false);
    }
    if !pressed {
        return None;
    }
    let is = |registry: &mut Registry, n: &str| input::action_matches(registry, n, ev, true, apple);
    if ce.code_completion && is(registry, "ui_text_completion_query") {
        request(registry, e, true, cause);
        return Some(true);
    }
    let (active, count) = read(registry, e, |a| {
        (a.completion.active, a.completion.options.len())
    })
    .unwrap_or_default();
    if active {
        let lines = completion_lines(registry, e);
        let moves: [(&str, Step); 4] = [
            ("ui_up", |s, n, _| if s > 0 { s - 1 } else { n - 1 }),
            ("ui_down", |s, n, _| if s + 1 < n { s + 1 } else { 0 }),
            ("ui_page_up", |s, _, l| s.saturating_sub(l)),
            ("ui_page_down", |s, n, l| (s + l).min(n - 1)),
        ];
        for (name, f) in moves {
            if is(registry, name) {
                assist(registry, e, |_, a| {
                    a.completion.selected = f(a.completion.selected, count, lines);
                    a.center = None;
                });
                publish(registry, e);
                return Some(true);
            }
        }
        if is(registry, "ui_text_caret_line_start") || is(registry, "ui_text_caret_line_end") {
            cancel(registry, e);
        }
        let replace = is(registry, "ui_text_completion_replace");
        if replace || is(registry, "ui_text_completion_accept") {
            confirm(registry, e, replace, cause);
            return Some(true);
        }
        if is(registry, "ui_cancel") {
            cancel(registry, e);
            return Some(true);
        }
        let edits: [(&str, Edit); 3] = [
            ("ui_text_backspace", |t| t.do_backspace(false, false)),
            ("ui_left", |t| t.move_caret_left(false, false)),
            ("ui_right", |t| t.move_caret_right(false, false)),
        ];
        for (name, f) in edits {
            if is(registry, name) {
                edit_caused(registry, e, cause, |t, _| f(t));
                view::adjust_viewport_to_caret(registry, e, 0);
                refilter(registry, e);
                return Some(true);
            }
        }
    }
    let hint = blob(registry, e, CODE_HINT_BLOB).is_some();
    if hint && is(registry, "ui_cancel") {
        clear_hint(registry, e);
        return Some(true);
    }
    if hint {
        let mut bare = k.clone();
        bare.modifiers.shift = false;
        let bare = Device::Key(bare);
        let moves = [
            "ui_text_caret_up",
            "ui_text_caret_down",
            "ui_text_caret_line_start",
            "ui_text_caret_line_end",
            "ui_text_caret_page_up",
            "ui_text_caret_page_down",
        ];
        if (moves.iter()).any(|n| input::action_matches(registry, n, &bare, true, apple)) {
            clear_hint(registry, e);
        }
    }
    None
}

/// Text typed into code edit `e`: `)` drops the code hint; the open completion filters again.
pub(crate) fn typed(registry: &mut Registry, e: Entity, text: &str) {
    if code(registry, e).is_none() {
        return;
    }
    if text.contains(')') {
        clear_hint(registry, e);
    }
    if read(registry, e, |a| a.completion.active).unwrap_or(false) {
        refilter(registry, e);
    }
}

// The pointer.

/// The completion popup of code edit `e` as Godot lays it out: the option rows' rect, the
/// scroll bar's rect, the rows shown and the first option shown.
struct Popup {
    rect: [f32; 4],
    scroll: [f32; 4],
    lines: usize,
    first: usize,
    row: f32,
}

fn contains(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[1] >= r[1] && p[0] < r[0] + r[2] && p[1] < r[1] + r[3]
}

fn constant(registry: &Registry, e: Entity, name: &str) -> f32 {
    value(registry, e, DATA_CONSTANT, name).int() as f32
}

fn completion_lines(registry: &Registry, e: Entity) -> usize {
    constant(registry, e, "completion_lines").max(1.0) as usize
}

/// Godot's `get_caret_draw_pos` of code edit `e`'s main caret: its x and the bottom of its
/// text.
fn caret_pos(registry: &Registry, e: Entity, f: &Frame) -> Option<[f32; 2]> {
    let font_h = text::string_size(registry, e, "").map_or(f.line_height, |s| s[1]);
    text_edit::peek(registry, e, |b, s| {
        let (line, col) = (b.caret_line(0), b.caret_column(0));
        let rows = &s.view.rows;
        let r = rows.iter().find(|r| {
            let last = !rows
                .iter()
                .any(|n| n.line == r.line && n.wrap == r.wrap + 1);
            r.line == line && col >= r.chars.start && (col < r.chars.end || last)
        })?;
        let h = r.text.ascent + r.text.descent;
        let h = if h > 0.0 { h } else { font_h };
        let x = r.x + view::caret_x(&r.text, col);
        Some([x.trunc(), (r.y + (f.line_height - h) / 2.0 + h).trunc()])
    })
    .flatten()
}

/// The code hint box's size (Godot's `code_hint_minsize`).
fn hint_size(registry: &Registry, e: Entity, hint: &str) -> [f32; 2] {
    let style = cascade_box(registry, e, "panel", "TooltipPanel");
    let min = style.map_or([0.0; 2], |b| min_size(registry, b));
    let font_h = text::string_size(registry, e, "").map_or(0.0, |s| s[1]);
    let spacing = constant(registry, e, "line_spacing");
    let lines: Vec<&str> = hint.split('\n').collect();
    let w = (lines.iter())
        .map(|l| text::string_size(registry, e, l).map_or(0.0, |s| s[0]))
        .fold(0.0, f32::max);
    let n = lines.len() as f32;
    [min[0] + w, min[1] + n * font_h + (spacing * n - 1.0)]
}

fn cascade_box(registry: &Registry, e: Entity, name: &str, ty: &str) -> Option<Entity> {
    crate::style::resolve(registry, e, DATA_STYLEBOX, name, ty).entity()
}

fn min_size(registry: &Registry, b: Entity) -> [f32; 2] {
    StyleBox::get(registry, b).map_or([0.0; 2], |s| s.min_size())
}

fn popup(registry: &Registry, e: Entity) -> Option<Popup> {
    let (options, selected, center, base) = read(registry, e, |a| {
        let c = &a.completion;
        (c.active && !c.options.is_empty())
            .then(|| (c.options.clone(), c.selected, a.center, c.base.clone()))
    })??;
    let looks = read(registry, e, |a| a.looks.clone()).unwrap_or_default();
    let f = view::frame(registry, e)?;
    let caret = caret_pos(registry, e, &f)?;
    let row = f.line_height;
    let n = options.len();
    let max_lines = completion_lines(registry, e);
    let mut lines = n.min(max_lines);
    let font_size = value(registry, e, DATA_FONT_SIZE, "font_size").int() as f32;
    let widest = (options.iter())
        .map(|o| {
            let swatch = looks.get(o.source).is_some_and(|l| l.value.is_some());
            let w = text::string_size(registry, e, &o.display).map_or(0.0, |s| s[0]);
            w.trunc() + if swatch { row } else { 0.0 }
        })
        .fold(0.0, f32::max);
    let longest = widest.min(constant(registry, e, "completion_max_width") * font_size);
    let sep =
        crate::style::resolve(registry, e, DATA_CONSTANT, "h_separation", "ItemList").int() as f32;
    let width = longest + sep + row + 2.0;
    let style_min = value(registry, e, DATA_STYLEBOX, "completion")
        .entity()
        .map_or([0.0; 2], |b| min_size(registry, b));
    let spacing = constant(registry, e, "line_spacing");
    let ce = code(registry, e)?;
    let hint = text_blob(registry, e, CODE_HINT_BLOB);
    let hint_h = if hint.is_empty() {
        0.0
    } else {
        hint_size(registry, e, &hint)[1]
    };
    let mut total = style_min[1] + lines as f32 * row;
    let mut min_y = caret[1] - row;
    let mut max_y = caret[1] + row + total;
    if ce.code_hint_draw_below {
        max_y += hint_h;
    } else {
        min_y -= hint_h;
    }
    let (above_fits, below_fits) = (min_y > total, max_y <= f.size[1]);
    let mut above = !below_fits && above_fits;
    if !below_fits && !above_fits {
        let space_above = caret[1] - row;
        let space_below = f.size[1] - caret[1];
        above = space_above > space_below;
        let room = if above { space_above } else { space_below } - style_min[1];
        lines = lines.min(((room / row) as usize).max(1));
        total = style_min[1] + lines as f32 * row;
    }
    let height = lines as f32 * row;
    let y = if above {
        let y = caret[1] - total - row + spacing;
        if ce.code_hint_draw_below {
            y
        } else {
            y - hint_h
        }
    } else {
        let y = caret[1] + (spacing / 2.0);
        if ce.code_hint_draw_below {
            y + hint_h
        } else {
            y
        }
    };
    let scroll_w = if n > max_lines {
        constant(registry, e, "completion_scroll_width")
    } else {
        0.0
    };
    let base_w = text::string_size(registry, e, &base)
        .map_or(0.0, |s| s[0])
        .trunc();
    let x = if caret[0] - base_w + width + scroll_w > f.size[0] {
        f.size[0] - width - scroll_w
    } else {
        caret[0] - base_w
    };
    let mid = center.unwrap_or(selected) as i64 - (lines / 2) as i64;
    let first = mid.clamp(0, (n - lines) as i64) as usize;
    Some(Popup {
        rect: [x, y, width, height],
        scroll: [x + width, y, scroll_w, height],
        lines,
        first,
        row,
    })
}

/// Pointer input on code edit `e` before its text edit sees it (Godot's CodeEdit
/// `gui_input` for the mouse): `Some` when the code edit decided, `None` to go on.
pub(crate) fn pointer(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    at: [f32; 2],
) -> Option<bool> {
    let ce = code(registry, e)?;
    let p = input::local_point(registry, e, at)?;
    let cause = if r.cause == luna_platform_module::INPUT_CAUSE_AGENT {
        crate::events::CAUSE_AGENT
    } else {
        crate::events::CAUSE_POINTER
    };
    if super::text_edit::keys::has_ime(registry, e) {
        return None;
    }
    let pop = popup(registry, e);
    let in_rect = pop.as_ref().is_some_and(|q| contains(q.rect, p));
    let in_scroll = pop.as_ref().is_some_and(|q| contains(q.scroll, p));
    let (drag, scroll_pressed) =
        read(registry, e, |a| (a.drag, a.scroll_pressed)).unwrap_or_default();
    let button = registry
        .symbol_name(Symbol(r.code))
        .unwrap_or("")
        .to_string();
    let pressed = r.flags & INPUT_PRESSED != 0;
    if r.kind == INPUT_WHEEL || r.kind == INPUT_MOUSE_BUTTON {
        let wheel = r.kind == INPUT_WHEEL;
        if !wheel && scroll_pressed && button == "Left" {
            assist(registry, e, |_, a| a.scroll_pressed = false);
            return Some(true);
        }
        if !wheel && drag && !pressed {
            assist(registry, e, |_, a| a.drag = false);
            return Some(true);
        }
        if let (true, Some(q)) = (in_rect, &pop) {
            if !wheel && !pressed {
                return Some(true);
            }
            if wheel {
                let down = r.dy < 0.0;
                assist(registry, e, |_, a| {
                    let c = &mut a.completion;
                    if down && c.selected + 1 < c.options.len() {
                        c.selected += 1;
                    } else if !down && r.dy > 0.0 && c.selected > 0 {
                        c.selected -= 1;
                    }
                    a.center = None;
                    a.drag = true;
                });
            } else if button == "Left" {
                let now = text_edit::now(registry);
                let row = q.first as f32 + (p[1] - q.rect[1]) / q.row;
                let double = assist(registry, e, |_, a| {
                    a.drag = true;
                    a.center.get_or_insert(a.completion.selected);
                    let n = a.completion.options.len();
                    a.completion.selected = (row.max(0.0) as usize).min(n - 1);
                    let near = |b: [f32; 2]| (p[0] - b[0]).hypot(p[1] - b[1]) < 5.0;
                    let double = a
                        .last_click
                        .is_some_and(|(t, at)| now - t < DOUBLE_CLICK && near(at));
                    a.last_click = if double { None } else { Some((now, p)) };
                    double
                });
                if double == Some(true) {
                    confirm(registry, e, false, cause);
                    return Some(true);
                }
            } else {
                assist(registry, e, |_, a| a.drag = true);
            }
            publish(registry, e);
            return Some(true);
        }
        if let (true, Some(q)) = (in_scroll, &pop) {
            if !wheel && button == "Left" && pressed {
                scroll_to(registry, e, q, p[1]);
                assist(registry, e, |_, a| {
                    (a.drag, a.scroll_pressed) = (true, true)
                });
                publish(registry, e);
            }
            return Some(true);
        }
        cancel(registry, e);
        clear_hint(registry, e);
        if !wheel && button == "Left" && !pressed && command_held(registry) {
            let word = text_blob(registry, e, LOOKUP_WORD_BLOB);
            if !word.is_empty()
                && let Some((line, col)) =
                    view::text_edit_line_column_at(registry, e, p, false, false)
            {
                let mut ev = event(registry, "symbol_lookup", cause, e);
                ev.i = [line as i64, col as i64];
                emit(registry, ev, word.as_bytes());
            }
        }
        return None;
    }
    if r.kind != INPUT_POINTER_MOVED {
        return None;
    }
    if ce.symbol_lookup_on_click {
        if command_held(registry) && r.buttons == 0 {
            lookup(registry, e, p, cause);
        } else {
            unlook(registry, e);
        }
    }
    if ce.symbol_tooltip_on_hover {
        let at = view::text_edit_line_column_at(registry, e, p, false, false);
        let word = at.map_or(String::new(), |(l, c)| lookup_word(registry, e, l, c));
        let now = text_edit::now(registry);
        assist(registry, e, |_, a| a.hover = at.map(|at| (at, word, now)));
    }
    let hovered = in_scroll;
    assist(registry, e, |_, a| a.scroll_hovered = hovered);
    if scroll_pressed && let Some(q) = &pop {
        scroll_to(registry, e, q, p[1]);
        publish(registry, e);
        return Some(true);
    }
    if in_rect {
        return Some(true);
    }
    // A drag that started on the popup is not the text edit's.
    drag.then_some(false)
}

/// Godot's `_update_scroll_selected_line`: the option at height `y` of the popup's bar.
fn scroll_to(registry: &mut Registry, e: Entity, q: &Popup, y: f32) {
    let t = ((y - q.scroll[1]) / q.scroll[3]).clamp(0.0, 1.0);
    assist(registry, e, |_, a| {
        let n = a.completion.options.len();
        a.completion.selected = (t * (n - 1) as f32) as usize;
        a.center = None;
    });
}

fn command_held(registry: &Registry) -> bool {
    let bit = if luna_platform::command_is_meta() {
        luna_platform_module::MOD_META
    } else {
        luna_platform_module::MOD_CTRL
    };
    registry
        .find_singleton(luna_platform_module::PLATFORM)
        .and_then(|p| registry.get::<luna_platform_module::KeyboardState>(p))
        .is_some_and(|k| k.modifiers & bit != 0)
}

fn lookup_word(registry: &mut Registry, e: Entity, line: usize, col: usize) -> String {
    with_area(registry, e, |_, b, _| b.lookup_word(line, col)).unwrap_or_default()
}

/// Ctrl over `p` of code edit `e`: the word there, sent with `symbol_validate` when it is new.
fn lookup(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    let at = view::text_edit_line_column_at(registry, e, p, false, false);
    let word = at.map_or(String::new(), |(l, c)| lookup_word(registry, e, l, c));
    let valid = text_blob(registry, e, LOOKUP_WORD_BLOB);
    let pending = read(registry, e, |a| a.pending.clone()).unwrap_or_default();
    if word == valid || word == pending {
        return;
    }
    assist(registry, e, |_, a| a.pending = word.clone());
    let mut ev = event(registry, "symbol_validate", cause, e);
    let (l, c) = at.unwrap_or((usize::MAX, usize::MAX));
    ev.i = [l as i64, c as i64];
    emit(registry, ev, word.as_bytes());
}

/// The lookup ends (Godot's `set_symbol_lookup_word_as_valid(false)`).
fn unlook(registry: &mut Registry, e: Entity) {
    assist(registry, e, |_, a| a.pending.clear());
    put_blob(registry, e, LOOKUP_WORD_BLOB, &[]);
}

/// Whether the pointer over code edit `e` is a hand: a confirmed symbol shows, or none and it
/// is over the popup (an arrow then).
pub(crate) fn cursor(registry: &Registry, e: Entity, p: [f32; 2]) -> Option<u8> {
    code(registry, e)?;
    if blob(registry, e, LOOKUP_WORD_BLOB).is_some_and(|w| !w.is_empty()) {
        return Some(super::button::CURSOR_POINTING_HAND);
    }
    let q = popup(registry, e)?;
    (contains(q.rect, p) || contains(q.scroll, p)).then_some(0)
}

// Drawing.

fn color(registry: &Registry, e: Entity, name: &str) -> [f32; 4] {
    value(registry, e, DATA_COLOR, name).color()
}

/// Code edit `e`'s popup part, spawned when missing, after its text part.
fn part(registry: &mut Registry, e: Entity) -> Entity {
    if let Some(p) = view::part(registry, e, COMPLETION_PART) {
        return p;
    }
    let p = spawn(registry, "label", Some(e)).expect("a code edit is a node");
    registry.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    let name = registry.intern(COMPLETION_PART).0;
    registry.insert(
        p,
        (UiPart {
            owner: Some(e),
            part: name,
        },),
    );
    let text = view::part(registry, e, view::TEXT_EDIT_TEXT_PART);
    let next = text.and_then(|t| {
        let kids = tree::children(registry, e);
        kids.iter()
            .position(|&k| k == t)
            .and_then(|i| kids.get(i + 1).copied())
    });
    if next != Some(p) {
        registry
            .attach(p, e, next)
            .expect("the popup part attaches");
    }
    registry.get_mut::<UiCanvas>(p).unwrap().clip_contents = true;
    registry.get_mut::<UiMouse>(p).unwrap().filter = MOUSE_IGNORE;
    let place = UiPlace {
        anchors: [0.0, 0.0, 1.0, 1.0],
        ..*registry.get::<UiPlace>(p).unwrap()
    };
    registry.insert(p, (place,));
    p
}

/// The code edit whose popup part `e` is.
fn owner(registry: &Registry, e: Entity) -> Option<Entity> {
    let p = registry.get::<UiPart>(e)?;
    let owner = p.owner?;
    registry.get::<UiCodeEdit>(owner)?;
    (registry.symbol_name(Symbol(p.part)) == Some(COMPLETION_PART)).then_some(owner)
}

/// Whether node `e` is a code edit's popup part.
pub(crate) fn is_popup(registry: &Registry, e: Entity) -> bool {
    owner(registry, e).is_some()
}

/// The code hint of code edit `te`: its box and the y of its first line's top.
fn hint_box(registry: &Registry, te: Entity) -> Option<(String, [f32; 4])> {
    let hint = text_blob(registry, te, CODE_HINT_BLOB);
    if hint.is_empty() || !caret_visible(registry, te) {
        return None;
    }
    let f = view::frame(registry, te)?;
    let caret = caret_pos(registry, te, &f)?;
    let size = hint_size(registry, te, &hint);
    let first = hint.split('\n').next().unwrap_or("");
    let before = first.split('\u{ffff}').next().unwrap_or("");
    let offset = text::string_size(registry, te, before)
        .map_or(0.0, |s| s[0])
        .trunc();
    let below = code(registry, te).is_some_and(|c| c.code_hint_draw_below);
    let spacing = constant(registry, te, "line_spacing");
    let y = if below {
        caret[1] + spacing / 2.0
    } else {
        caret[1] - (size[1] + f.line_height) + spacing
    };
    Some((hint, [caret[0] - offset, y, size[0], size[1]]))
}

fn caret_visible(registry: &Registry, te: Entity) -> bool {
    registry
        .get::<UiState>(te)
        .is_some_and(|s| s.flags & STATE_FOCUSED != 0)
}

/// What popup part `e` draws under its text: the code hint's box and the parameter's
/// underline and highlight; the completion box, the selected row, matches, swatches, icons
/// and the scroll bar.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let Some(te) = owner(registry, e) else {
        return vec![];
    };
    let mut out = DrawList::new();
    let font_h = text::string_size(registry, te, "").map_or(0.0, |s| s[1]);
    let spacing = constant(registry, te, "line_spacing");
    if let Some((hint, rect)) = hint_box(registry, te) {
        let style = cascade_box(registry, te, "panel", "TooltipPanel");
        if let Some(b) = style {
            out.style_box(b, rect);
        }
        let offset = style.map_or([0.0; 2], |b| box_offset(registry, b));
        let hint_color =
            crate::style::resolve(registry, te, DATA_COLOR, "font_color", "TooltipLabel").color();
        let mut yofs = 0.0;
        for (i, line) in hint.split('\n').enumerate() {
            let marks: Vec<usize> = line.match_indices('\u{ffff}').map(|m| m.0).collect();
            if let (Some(&a), Some(&z)) = (marks.first(), marks.last()) {
                let w = |s: &str| {
                    text::string_size(registry, te, s)
                        .map_or(0.0, |s| s[0])
                        .trunc()
                };
                let (begin, end) = (w(&line[..a]), w(&line[..z]));
                if end > 0.0 {
                    let bx = rect[0] + offset[0] + begin;
                    let by = rect[1] + offset[1] + font_h + font_h * i as f32 + yofs;
                    out.line([bx, by], [bx + end - begin, by], hint_color, 2.0, false);
                    let mut faint = hint_color;
                    faint[3] *= 0.2;
                    out.rect(
                        [bx, by - font_h, end - begin, font_h],
                        faint,
                        true,
                        -1.0,
                        false,
                    );
                }
            }
            yofs += spacing;
        }
    }
    let Some(q) = popup(registry, te).filter(|_| caret_visible(registry, te)) else {
        return out.to_bytes();
    };
    let Some((options, selected, looks, hovered, pressed)) = read(registry, te, |a| {
        let c = &a.completion;
        (
            c.options.clone(),
            c.selected,
            a.looks.clone(),
            a.scroll_hovered,
            a.scroll_pressed,
        )
    }) else {
        return out.to_bytes();
    };
    let [x, y, w, h] = q.rect;
    let scroll_w = q.scroll[2];
    if let Some(b) = value(registry, te, DATA_STYLEBOX, "completion").entity() {
        let o = box_offset(registry, b);
        let m = min_size(registry, b);
        out.style_box(b, [x - o[0], y - o[1], w + m[0] + scroll_w, h + m[1]]);
    }
    let bg = color(registry, te, "completion_background_color");
    if bg[3] > 0.01 {
        out.rect([x, y, w + scroll_w, h], bg, true, -1.0, false);
    }
    let row = q.row;
    let sel_y = y + (selected as f32 - q.first as f32) * row;
    out.rect(
        [x, sel_y, w, row],
        color(registry, te, "completion_selected_color"),
        true,
        -1.0,
        false,
    );
    let sep =
        crate::style::resolve(registry, te, DATA_CONSTANT, "h_separation", "ItemList").int() as f32;
    let existing = color(registry, te, "completion_existing_color");
    let checker = value(registry, te, DATA_ICON, "completion_color_bg").entity();
    for i in 0..q.lines {
        let l = q.first + i;
        let Some(o) = options.get(l) else { continue };
        let top = y + i as f32 * row;
        let look = looks.get(o.source).copied();
        if let Some(icon) = look.and_then(|l| l.icon) {
            let s = row * 0.7;
            out.texture_rect(
                icon,
                [x + (row - s) / 2.0, top + (row - s) / 2.0, s, s],
                false,
                [1.0; 4],
                false,
            );
        }
        if let Some(v) = look.and_then(|l| l.value) {
            let swatch = [x + w - row, top, row, row];
            if v[3] < 1.0
                && let Some(c) = checker
            {
                out.texture_rect(c, swatch, true, [1.0; 4], false);
            }
            out.rect(swatch, v, true, -1.0, false);
        }
        let display: Vec<char> = o.display.chars().collect();
        let mx = x + row + sep;
        for &(at, len) in &o.matches {
            let width = |s: &[char]| {
                let s: String = s.iter().collect();
                text::string_size(registry, te, &s)
                    .map_or(0.0, |s| s[0])
                    .trunc()
            };
            let (ofs, mw) = (
                width(&display[..at]),
                width(&display[at..(at + len).min(display.len())]),
            );
            out.rect([mx + ofs, top, mw, row], existing, true, -1.0, false);
        }
    }
    if scroll_w > 0.0 {
        let c = if hovered || pressed {
            color(registry, te, "completion_scroll_hovered_color")
        } else {
            color(registry, te, "completion_scroll_color")
        };
        let n = options.len() as f32;
        let r = completion_lines(registry, te) as f32 / n;
        let o = q.first as f32 / n;
        out.rect([x + w, y + o * h, scroll_w, h * r], c, true, -1.0, false);
    }
    out.to_bytes()
}

/// Godot's `StyleBox::get_offset`: the left and top margins.
fn box_offset(registry: &Registry, b: Entity) -> [f32; 2] {
    StyleBox::get(registry, b).map_or([0.0; 2], |s| [s.margin(0), s.margin(1)])
}

/// The glyphs of popup part `e`: the code hint's lines and the options shown.
pub(crate) fn text_draws(
    registry: &Registry,
    e: Entity,
    _size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let te = owner(registry, e)?;
    let style = text::shape(registry, e)?.style;
    let mut out = Vec::new();
    if let Some((hint, rect)) = hint_box(registry, te) {
        let offset = cascade_box(registry, te, "panel", "TooltipPanel")
            .map_or([0.0; 2], |b| box_offset(registry, b));
        let c =
            crate::style::resolve(registry, te, DATA_COLOR, "font_color", "TooltipLabel").color();
        let font_h = text::string_size(registry, te, "").map_or(0.0, |s| s[1]);
        let spacing = constant(registry, te, "line_spacing");
        let mut yofs = 0.0;
        for (i, line) in hint.split('\n').enumerate() {
            let plain: String = line.chars().filter(|&c| c != '\u{ffff}').collect();
            if let Some(t) = shape_str(registry, te, &plain) {
                let at = [
                    (rect[0] + offset[0]).round(),
                    (rect[1] + offset[1] + t.ascent + font_h * i as f32 + yofs).round(),
                ];
                push_glyphs(&mut out, &t, at, |_, _| Some(c));
            }
            yofs += spacing;
        }
    }
    if let Some(q) = popup(registry, te).filter(|_| caret_visible(registry, te)) {
        let (options, looks) = read(registry, te, |a| {
            (a.completion.options.clone(), a.looks.clone())
        })?;
        let sep = crate::style::resolve(registry, te, DATA_CONSTANT, "h_separation", "ItemList")
            .int() as f32;
        let [x, y, w, _] = q.rect;
        let end = x + w;
        for i in 0..q.lines {
            let Some(o) = options.get(q.first + i) else {
                continue;
            };
            let Some(t) = shape_str(registry, te, &o.display) else {
                continue;
            };
            let c = looks.get(o.source).map_or([1.0; 4], |l| l.color);
            let top = y + i as f32 * q.row + ((q.row - (t.ascent + t.descent)) / 2.0).trunc();
            push_glyphs(&mut out, &t, [x + q.row + sep, top + t.ascent], |g, pen| {
                (pen + g.advance <= end).then_some(c)
            });
        }
    }
    Some((style, out))
}

/// After layout: marks code edit `e`'s popup part when what it draws changed.
pub(crate) fn after_layout(registry: &mut Registry, e: Entity) {
    let Some(p) = view::part(registry, e, COMPLETION_PART) else {
        return;
    };
    let mut h = std::hash::DefaultHasher::new();
    blob(registry, e, CODE_HINT_BLOB).hash(&mut h);
    blob(registry, e, COMPLETION_SHOWN_BLOB).hash(&mut h);
    caret_visible(registry, e).hash(&mut h);
    read(registry, e, |a| {
        (
            a.completion.selected,
            a.center,
            a.scroll_hovered,
            a.scroll_pressed,
        )
            .hash(&mut h);
    });
    if let Some(f) = view::frame(registry, e) {
        f.size.map(f32::to_bits).hash(&mut h);
        caret_pos(registry, e, &f)
            .map(|c| c.map(f32::to_bits))
            .hash(&mut h);
    }
    let key = h.finish();
    if registry.get::<UiTextEditPaint>(p).map(|k| k.key) != Some(key) {
        registry.insert(p, (UiTextEditPaint { key },));
    }
}

/// Under the text of code edit `te`: its line length guidelines (Godot's `_draw_guidelines`).
pub(crate) fn draw_guidelines(registry: &Registry, te: Entity, f: &Frame, out: &mut DrawList) {
    let Some(bytes) = blob(registry, te, GUIDELINES_BLOB) else {
        return;
    };
    if code(registry, te).is_none() {
        return;
    }
    let (beg, end) = (f.margins[0].ceil() + f.gutters, f.text_end());
    let first = color(registry, te, "line_length_guideline_color");
    for (i, w) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let column = u32::from_le_bytes(*w) as usize;
        let pos = text::string_size(registry, te, &"0".repeat(column))
            .map_or(0.0, |s| s[0])
            .trunc();
        let x = (beg + pos - f.h_scroll as f32).trunc();
        if x <= beg || x >= end {
            continue;
        }
        let mut c = first;
        if i > 0 {
            c[3] *= 0.6;
        }
        let x = if f.rtl { f.size[0] - x } else { x };
        out.line([x, 0.0], [x, f.size[1]], c, -1.0, false);
    }
}

/// Over the text of code edit `te`: the confirmed symbol underlined wherever it shows.
pub(crate) fn draw_lookup(
    registry: &Registry,
    te: Entity,
    f: &Frame,
    rows: &[ShownRow],
    b: &MultilineBuffer,
    out: &mut DrawList,
) {
    let word = text_blob(registry, te, LOOKUP_WORD_BLOB);
    let starts = word
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '.');
    if code(registry, te).is_none() || !starts {
        return;
    }
    let editable = registry
        .get::<super::line_edit::UiTextEdit>(te)
        .is_some_and(|t| t.editable);
    let c = color(
        registry,
        te,
        if editable {
            "font_color"
        } else {
            "font_readonly_color"
        },
    );
    let Some((t, font, size)) = text::theme_font(registry, te) else {
        return;
    };
    let m = t.db().metrics(font, size);
    let thickness = m.underline_thickness.max(1.0);
    let (beg, end) = (f.text_x(), f.text_end());
    let n = word.chars().count();
    for r in rows {
        let line = b.line(r.line);
        for col in super::text_edit::draw::occurrences(
            line,
            &word,
            SEARCH_MATCH_CASE | luna_text::SEARCH_WHOLE_WORDS,
        ) {
            let (a, z) = (col.max(r.chars.start), (col + n).min(r.chars.end));
            if a >= z {
                continue;
            }
            for s in r.text.selection(a as u32, z as u32) {
                let x0 = (r.x + s.start).max(beg);
                let x1 = (r.x + s.end).min(end);
                if x1 <= x0 {
                    continue;
                }
                let y = r.y + (f.line_height - (r.text.ascent + r.text.descent)) / 2.0;
                let y = y + r.text.ascent.ceil() + m.underline_position.ceil();
                out.rect([x0, y, x1 - x0, thickness], c, true, -1.0, false);
            }
        }
    }
}
