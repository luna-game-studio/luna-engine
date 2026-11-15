//! Interaction with a rich text label (Godot's `gui_input`, selection and context menu): links
//! (`[url]` meta items) are hovered and clicked, hints, image tooltips and link tooltips show
//! as the label's tooltip, and with `selection_enabled` presses and drags select (a double
//! click a word, a triple click a paragraph), `ui_copy` and the context menu copy, and
//! `ui_text_select_all` selects everything.

use luna_ecs::{Entity, Registry, Symbol};
use luna_platform::Services;
use luna_platform_module::{INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, InputEvent};
use luna_text::rich::{ItemKind, RichDraw};

use super::*;
use crate::widgets::button::CURSOR_POINTING_HAND;
use crate::widgets::line_edit::CURSOR_IBEAM;

/// Context menu options (Godot's `MenuItems`), for [`rich_text_menu_option`].
pub const RICH_MENU_COPY: u32 = 0;
pub const RICH_MENU_SELECT_ALL: u32 = 1;

/// Seconds within which a second left press near the first is a double click.
const DOUBLE_CLICK: f64 = 0.5;
/// Seconds after a double click within which a third press selects the paragraph.
const TRIPLE_CLICK: f64 = 0.6;
/// Units a press may be from the last one and still count as its double or triple click.
const CLICK_TOLERANCE: f32 = 5.0;

/// What extends a drag selection: characters, words or paragraphs.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Single,
    Double,
    Triple,
}

/// A label's pointer bookkeeping (part of its node in the module cache).
#[derive(Default)]
pub(super) struct Click {
    last: f64,
    at: [f32; 2],
    last_double: f64,
    double_at: [f32; 2],
    mode: Mode,
    /// The character pressed on while drag selecting.
    anchor: Option<u32>,
    /// The scroll position at the press; a link click needs it unchanged.
    scroll: f32,
    /// The double click's release clicks no link.
    double: bool,
    /// The pointer in the label, and the tooltip of what it is over.
    pub pointer: Option<[f32; 2]>,
    pub tooltip: Option<String>,
}

fn services(registry: &Registry) -> Option<Services> {
    luna_platform_module::services(registry)
}

fn edit_node<R>(registry: &Registry, e: Entity, f: impl FnOnce(&mut Node) -> R) -> Option<R> {
    let docs = crate::widgets::rich_text::RICH_DOCS.get(registry)?;
    let mut nodes = docs.nodes.lock().unwrap();
    nodes.get_mut(&e).map(f)
}

/// What node `e` shows now.
fn shown(registry: &Registry, e: Entity) -> Option<RichDraw> {
    let r = *registry.get::<UiRichText>(e)?;
    edit_node(registry, e, |n| draw::drawn(registry, e, n, &r).0)
}

/// The glyph under `p` (local units): the item that styles it and its document character.
fn glyph_at(d: &RichDraw, p: [f32; 2]) -> Option<(u32, u32)> {
    let hit = |g: &&luna_text::rich::RichGlyph| {
        let l = d.lines.get(g.line as usize)?;
        let pen = g.at[0] - g.glyph.offset[0];
        let (x0, x1) = (
            pen.min(pen + g.glyph.advance),
            pen.max(pen + g.glyph.advance),
        );
        let inside = (x0..x1).contains(&p[0]) && (l.rect[1]..l.rect[1] + l.rect[3]).contains(&p[1]);
        Some(inside)
    };
    let g = d.glyphs.iter().rev().find(|g| hit(g) == Some(true))?;
    Some((g.item, g.char))
}

/// The document character nearest `p` for selecting (Godot's `_find_click`): the line at its
/// height (the nearest one above or below), then the character boundary nearest its x.
fn char_at(d: &RichDraw, p: [f32; 2]) -> Option<u32> {
    let inside = |r: &[f32; 4]| (r[1]..r[1] + r[3]).contains(&p[1]);
    let line = (d.lines.iter().enumerate())
        .rev()
        .find(|(_, l)| inside(&l.rect))
        .or_else(|| {
            let dist = |l: &luna_text::rich::RichLine| {
                (l.rect[1] - p[1])
                    .abs()
                    .min((l.rect[1] + l.rect[3] - p[1]).abs())
            };
            let main = d.lines.iter().enumerate().filter(|(_, l)| l.frame == 0);
            main.min_by(|a, b| dist(a.1).total_cmp(&dist(b.1)))
        })?;
    let (li, l) = (line.0 as u32, line.1);
    let mut best = (f32::INFINITY, l.chars.start);
    for g in d.glyphs.iter().filter(|g| g.line == li) {
        let pen = g.at[0] - g.glyph.offset[0];
        let end = g.char + g.glyph.cluster.len() as u32;
        for (x, c) in [(pen, g.char), (pen + g.glyph.advance, end)] {
            let dx = (x - p[0]).abs();
            if dx < best.0 {
                best = (dx, c);
            }
        }
    }
    Some(best.1.clamp(l.chars.start, l.chars.end))
}

/// The link item enclosing `item`, if any.
fn meta_of(doc: &luna_text::rich::RichDoc, item: u32) -> Option<u32> {
    doc.find_item(item, |k| matches!(k, ItemKind::Meta { .. }))
}

fn meta_text(doc: &luna_text::rich::RichDoc, m: i32) -> String {
    match usize::try_from(m).ok().map(|m| &doc.items()[m].kind) {
        Some(ItemKind::Meta { meta, .. }) => meta.clone(),
        _ => String::new(),
    }
}

/// What the pointer at `p` is over: the link item and the tooltip (Godot's
/// `get_tooltip`: a hint's description, else an image's tooltip, else a link's).
fn over(registry: &Registry, e: Entity, p: [f32; 2]) -> (i32, Option<String>) {
    let Some(d) = shown(registry, e) else {
        return (-1, None);
    };
    edit_node(registry, e, |n| {
        let doc = &n.doc;
        let image = d.objects.iter().rev().find(|o| {
            let r = o.rect;
            (r[0]..r[0] + r[2]).contains(&p[0]) && (r[1]..r[1] + r[3]).contains(&p[1])
        });
        let item = glyph_at(&d, p).map(|g| g.0).or(image.map(|o| o.item));
        let Some(item) = item else {
            return (-1, None);
        };
        let meta = meta_of(doc, item).map_or(-1, |m| m as i32);
        let hint = doc.find(item, |k| match k {
            ItemKind::Hint(h) => Some(h.clone()),
            _ => None,
        });
        let img = image.and_then(|o| match &doc.items()[o.item as usize].kind {
            ItemKind::Image(i) if !i.tooltip.is_empty() => Some(i.tooltip.clone()),
            _ => None,
        });
        let link = doc.find(item, |k| match k {
            ItemKind::Meta { tooltip, .. } if !tooltip.is_empty() => Some(tooltip.clone()),
            _ => None,
        });
        (meta, hint.or(img).or(link))
    })
    .unwrap_or((-1, None))
}

fn emit_meta(registry: &mut Registry, e: Entity, kind: &str, text: &str, cause: u32) {
    let ev = events::event(registry, kind, cause, e);
    events::emit(registry, ev, text.as_bytes());
}

fn meta_string(registry: &Registry, e: Entity, m: i32) -> String {
    edit_node(registry, e, |n| meta_text(&n.doc, m)).unwrap_or_default()
}

/// Hovering link `m` (-1 for none): `meta_hover_ended` for the one left, then
/// `meta_hover_started` for the new one, and the pointer's shape over it.
pub(super) fn hover(registry: &mut Registry, e: Entity, m: i32, cause: u32) {
    let st = state(registry, e);
    if st.hovered != m {
        if st.hovered >= 0 {
            let text = meta_string(registry, e, st.hovered);
            emit_meta(registry, e, "meta_hover_ended", &text, cause);
        }
        put(registry, e, UiRichTextState { hovered: m, ..st });
        if m >= 0 {
            let text = meta_string(registry, e, m);
            emit_meta(registry, e, "meta_hover_started", &text, cause);
        }
    }
    let selecting = edit_node(registry, e, |n| n.click.anchor.is_some()).unwrap_or(false);
    let cursor = match () {
        _ if selecting => CURSOR_IBEAM,
        _ if m >= 0 => CURSOR_POINTING_HAND,
        _ => 0,
    };
    if let Some(mouse) = registry.get::<UiMouse>(e).filter(|m| m.cursor != cursor) {
        let mouse = UiMouse { cursor, ..*mouse };
        registry.insert(e, (mouse,));
    }
}

/// The tooltip of what the pointer is over in node `e` (a hint, an image's, a link's), if any.
pub(crate) fn tooltip(registry: &Registry, e: Entity) -> Option<String> {
    edit_node(registry, e, |n| n.click.tooltip.clone()).flatten()
}

fn set_selection(registry: &mut Registry, e: Entity, from: u32, to: u32) {
    let st = state(registry, e);
    let selection = if from < to {
        [from as i32, to as i32 - 1]
    } else {
        [-1, -1]
    };
    put(registry, e, UiRichTextState { selection, ..st });
}

/// Pointer input on rich text label `e`: links, selecting and the context menu. Returns
/// whether it took the record (presses).
pub(super) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&rt) = registry.get::<UiRichText>(e) else {
        return false;
    };
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let cause = cause(r);
    match r.kind {
        INPUT_POINTER_MOVED => {
            let (m, tip) = over(registry, e, p);
            edit_node(registry, e, |n| {
                n.click.pointer = Some(p);
                n.click.tooltip = tip;
            });
            hover(registry, e, m, cause);
            if r.buttons & 1 != 0 {
                drag_select(registry, e, p);
            }
            false
        }
        INPUT_MOUSE_BUTTON => {
            let pressed = r.flags & INPUT_PRESSED != 0;
            match registry.symbol_name(Symbol(r.code)) {
                Some("Left") if pressed => {
                    press(registry, e, &rt, p);
                    true
                }
                Some("Left") => {
                    release(registry, e, p, cause);
                    false
                }
                Some("Right") if rt.context_menu => {
                    if pressed {
                        let _ = input::grab_focus(registry, e);
                        open_menu(registry, e, at);
                    }
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn now(registry: &Registry) -> f64 {
    super::now(registry)
}

fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < CLICK_TOLERANCE
}

fn set_primary(registry: &Registry, text: &str) {
    if let Some(s) = services(registry).filter(|_| !text.is_empty()) {
        s.set_primary(text);
    }
}

fn press(registry: &mut Registry, e: Entity, rt: &UiRichText, p: [f32; 2]) {
    let t = now(registry);
    let scroll = state(registry, e).scroll;
    let Some(click) = edit_node(registry, e, |n| {
        let c = &mut n.click;
        let double = t - c.last < DOUBLE_CLICK && near(p, c.at);
        let triple = !double && t - c.last_double < TRIPLE_CLICK && near(p, c.double_at);
        c.last = if double { f64::NEG_INFINITY } else { t };
        c.at = p;
        c.scroll = scroll;
        c.double = double;
        if double {
            (c.last_double, c.double_at) = (t, p);
        }
        (double, triple)
    }) else {
        return;
    };
    if !rt.selection_enabled {
        return;
    }
    let Some(d) = shown(registry, e) else { return };
    let Some(c) = char_at(&d, p) else { return };
    let (double, triple) = click;
    let range = edit_node(registry, e, |n| match () {
        _ if triple => n.layout.paragraph_range(c).map(|r| (Mode::Triple, r)),
        _ if double => n.layout.word_at(c).map(|r| (Mode::Double, r)),
        _ => Some((Mode::Single, c..c)),
    })
    .flatten();
    let Some((mode, range)) = range else { return };
    edit_node(registry, e, |n| {
        n.click.mode = mode;
        n.click.anchor = Some(c);
    });
    set_selection(registry, e, range.start, range.end);
    if mode != Mode::Single {
        let text = rich_text_selected_text(registry, e).unwrap_or_default();
        set_primary(registry, &text);
    }
}

/// Extends the selection from the pressed character to the one at `p`, whole words after a
/// double click and whole paragraphs after a triple click.
fn drag_select(registry: &mut Registry, e: Entity, p: [f32; 2]) {
    let Some((Some(anchor), mode)) = edit_node(registry, e, |n| (n.click.anchor, n.click.mode))
    else {
        return;
    };
    // Dragging above or below the label scrolls it, faster the farther out (Godot's
    // `_update_selection`, here per pointer move).
    let h = registry.get::<UiRect>(e).map_or(0.0, |r| r.size[1]);
    let by = match p[1] {
        y if y < 0.0 => -2.0 * (1.0 - y / 15.0),
        y if y > h => 2.0 * (1.0 + (y - h) / 15.0),
        _ => 0.0,
    };
    if let Some(bar) = find_bar(registry, e).filter(|_| by != 0.0) {
        range::scroll(registry, bar, by as f64, events::CAUSE_POINTER);
    }
    let Some(d) = shown(registry, e) else { return };
    let Some(c) = char_at(&d, [p[0], p[1].clamp(0.0, h)]) else {
        return;
    };
    let (mut from, mut to) = (anchor.min(c), anchor.max(c));
    edit_node(registry, e, |n| match mode {
        Mode::Double => {
            from = n.layout.word_at(from).map_or(from, |w| w.start);
            to = n.layout.word_at(to).map_or(to, |w| w.end);
        }
        Mode::Triple => {
            from = n.layout.paragraph_range(from).map_or(from, |w| w.start);
            to = n.layout.paragraph_range(to).map_or(to, |w| w.end);
        }
        Mode::Single => {}
    });
    set_selection(registry, e, from, to);
}

fn release(registry: &mut Registry, e: Entity, p: [f32; 2], cause: u32) {
    let text = rich_text_selected_text(registry, e).unwrap_or_default();
    set_primary(registry, &text);
    let st = state(registry, e);
    let (double, scroll) = edit_node(registry, e, |n| {
        n.click.anchor = None;
        (n.click.double, n.click.scroll)
    })
    .unwrap_or((true, 0.0));
    if !double && scroll == st.scroll && st.selection[0] < 0 {
        let (m, _) = over(registry, e, p);
        if m >= 0 {
            let text = meta_string(registry, e, m);
            emit_meta(registry, e, "meta_clicked", &text, cause);
        }
    }
    let m = state(registry, e).hovered;
    hover(registry, e, m, cause);
}

/// Keys on the focused label: `ui_text_select_all` and `ui_copy` with `shortcut_keys`, and
/// `ui_menu` opening the context menu at the label's centre.
pub(super) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    let Some(&rt) = registry.get::<UiRichText>(e) else {
        return false;
    };
    if r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    if rt.shortcut_keys {
        if matches(registry, "ui_text_select_all") {
            rich_text_select_all(registry, e);
            return true;
        }
        if matches(registry, "ui_copy") {
            copy(registry, e);
            return true;
        }
    }
    if matches(registry, "ui_menu") {
        if rt.context_menu {
            let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            let [a, b, c, d, tx, ty] = registry.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
            let (x, y) = (size[0] / 2.0, size[1] / 2.0);
            open_menu(registry, e, [a * x + c * y + tx, b * x + d * y + ty]);
        }
        return true;
    }
    false
}

/// Copies the selection to the clipboard when there is one.
fn copy(registry: &mut Registry, e: Entity) {
    let text = rich_text_selected_text(registry, e).unwrap_or_default();
    if let Some(s) = services(registry).filter(|_| !text.is_empty()) {
        s.set_clipboard(&text);
    }
}

/// The context menu of label `e`, made on first use: a `popup_menu` it owns, items Copy and
/// Select All.
fn menu(registry: &mut Registry, e: Entity) -> Option<Entity> {
    let st = state(registry, e);
    if let Some(m) = st.menu.filter(|&m| registry.contains(m)) {
        return Some(m);
    }
    let m = spawn(registry, "popup_menu", None).ok()?;
    registry.get_mut::<UiWindow>(m)?.owner = Some(e);
    let (copy, all) = (
        luna_i18n::msg("ui.edit.copy"),
        luna_i18n::msg("ui.edit.select_all"),
    );
    widgets::menu::add_item(registry, m, copy, RICH_MENU_COPY as i64).ok()?;
    widgets::menu::add_item(registry, m, all, RICH_MENU_SELECT_ALL as i64).ok()?;
    put(
        registry,
        e,
        UiRichTextState {
            menu: Some(m),
            ..st
        },
    );
    Some(m)
}

/// Pops the context menu up at `at` (screen units), its items enabled while selecting is.
fn open_menu(registry: &mut Registry, e: Entity, at: [f32; 2]) {
    let enabled = registry
        .get::<UiRichText>(e)
        .is_some_and(|r| r.selection_enabled);
    let Some(m) = menu(registry, e) else { return };
    for i in widgets::menu::menu_items(registry, m) {
        if let Some(it) = registry.get_mut::<widgets::menu::UiMenuItem>(i)
            && it.disabled == enabled
        {
            it.disabled = !enabled;
        }
    }
    if let Some(w) = registry.get_mut::<UiWindow>(m) {
        w.position = at;
    }
    let _ = widgets::menu::open_menu(registry, m, None);
}

/// Applies a context menu item pressed for a rich text label.
pub(super) fn menu_pressed(registry: &mut Registry, menu: Entity, option: u32) {
    let owner = registry.get::<UiWindow>(menu).and_then(|w| w.owner);
    if let Some(o) = owner.filter(|&o| state(registry, o).menu == Some(menu)) {
        let _ = rich_text_menu_option(registry, o, option);
    }
}

/// Runs context menu option `option` on rich text label `e` (Godot's `menu_option`): Copy copies
/// the selection, or all the text without tags when nothing is selected; Select All selects
/// everything.
pub fn rich_text_menu_option(
    registry: &mut Registry,
    e: Entity,
    option: u32,
) -> Result<(), String> {
    rich_of(registry, e)?;
    match option {
        RICH_MENU_COPY => {
            let mut text = rich_text_selected_text(registry, e)?;
            if text.is_empty() {
                text = rich_text_parsed_text(registry, e)?;
            }
            if let Some(s) = services(registry) {
                s.set_clipboard(&text);
            }
        }
        RICH_MENU_SELECT_ALL => rich_text_select_all(registry, e),
        _ => {}
    }
    Ok(())
}

/// Whether rich text label `e`'s context menu is shown (Godot's `is_menu_visible`).
pub fn rich_text_is_menu_visible(registry: &Registry, e: Entity) -> bool {
    let menu = registry.get::<UiRichTextState>(e).and_then(|s| s.menu);
    menu.is_some_and(|m| registry.contains(m) && crate::overlay::is_shown(registry, m))
}

/// Selects all of rich text label `e`'s text while selecting is enabled (Godot's `select_all`).
pub fn rich_text_select_all(registry: &mut Registry, e: Entity) {
    if !registry
        .get::<UiRichText>(e)
        .is_some_and(|r| r.selection_enabled)
    {
        return;
    }
    let total = rich_text_read(registry, e, |d, _| d.total_character_count()).unwrap_or(0);
    set_selection(registry, e, 0, total);
}

/// Clears rich text label `e`'s selection (Godot's `deselect`).
pub fn rich_text_deselect(registry: &mut Registry, e: Entity) {
    if registry
        .get::<UiRichTextState>(e)
        .is_some_and(|s| s.selection[0] >= 0)
    {
        set_selection(registry, e, 0, 0);
    }
}

/// The selected text of rich text label `e` (Godot's `get_selected_text`): empty without a
/// selection or with selecting off.
pub fn rich_text_selected_text(registry: &mut Registry, e: Entity) -> Result<String, String> {
    let r = rich_of(registry, e)?;
    let s = state(registry, e).selection;
    if !r.selection_enabled || s[0] < 0 {
        return Ok(String::new());
    }
    rich_text_read(registry, e, |d, _| {
        d.text_range(s[0] as u32, s[1] as u32 + 1)
    })
}
