//! Accept and confirmation dialogs (`accept_dialog`, `confirmation_dialog`; Godot's AcceptDialog
//! and ConfirmationDialog): exclusive, decorated window roots showing a message, any content the
//! game adds, and a row of buttons.
//!
//! Parts, made when the dialog is first shown, laid out or given a button: `background` (a
//! `panel` over the whole window drawn with the dialog's `panel` box), `message` (a label showing
//! the dialog's `luna-ui::text` blob) and `buttons` (an hbox: a spacer, OK, a spacer, and every
//! added button beside a spacer of its own). The arranger gives the label and every content
//! child the inside of the `panel` box above the row, and the row the bottom.
//!
//! Events (source the dialog): pressing OK hides the dialog at once (with `hide_on_ok`), then
//! emits `confirmed`; Cancel, `ui_close_dialog` (Escape) while it holds the window focus, a close
//! request, and its parent window taking the focus (a non-exclusive popup dialog) emit `canceled`
//! and hide it at the end of the frame; a button added with an action emits `custom_action`.

use luna_ecs::{Entity, World, component};

use crate::layout::arrangers::{Kid, Me, add_spacer, kid, largest};
use crate::overlay::*;
use crate::style::{DATA_CONSTANT, DATA_STYLEBOX, StyleBox, ThemeValue, value};
use crate::text::{TEXT_BLOB, UiLabel};
use crate::*;

/// `UiDialogButton::role` values.
pub const DIALOG_BUTTON_OTHER: u8 = 0;
pub const DIALOG_BUTTON_OK: u8 = 1;
pub const DIALOG_BUTTON_CANCEL: u8 = 2;

/// `UiSettings::swap_cancel_ok` values (Godot's `gui/common/swap_cancel_ok`): Cancel left of OK
/// or right of it; auto puts OK first on Windows and the web.
pub const SWAP_CANCEL_OK_AUTO: u8 = 0;
pub const SWAP_CANCEL_OK_CANCEL_FIRST: u8 = 1;
pub const SWAP_CANCEL_OK_OK_FIRST: u8 = 2;

/// Part names of a dialog.
pub const BACKGROUND_PART: &str = "background";
pub const MESSAGE_PART: &str = "message";
pub const BUTTONS_PART: &str = "buttons";

component! {
    /// A dialog: `hide_on_ok` hides it when OK is pressed, `close_on_escape` cancels it on
    /// `ui_close_dialog`, `autowrap` wraps its message by words. `with_cancel` gives it a Cancel
    /// button when its parts are made (a confirmation dialog).
    pub struct UiDialog {
        pub hide_on_ok: bool,
        pub close_on_escape: bool,
        pub autowrap: bool,
        pub with_cancel: bool,
    }
}

impl Default for UiDialog {
    fn default() -> Self {
        UiDialog {
            hide_on_ok: true,
            close_on_escape: true,
            autowrap: false,
            with_cancel: false,
        }
    }
}

component! {
    /// A button in the row of `dialog`: its `role` (`DIALOG_BUTTON_*`), the spacer shown and
    /// hidden with it, and the action (a symbol; 0 none) its press reports in `custom_action`.
    #[derive(Default)]
    pub struct UiDialogButton {
        pub dialog: Option<Entity>,
        pub spacer: Option<Entity>,
        pub action: u32,
        pub role: u8,
    }
}

component! {
    /// Input of `luna.ui.dialog.v1` `add_button`.
    #[derive(Default)]
    pub struct DialogAddButton { pub dialog: Option<Entity>, pub action: u32, pub right: u32 }
}

component! {
    /// Input of `luna.ui.dialog.v1` `add_cancel_button`.
    #[derive(Default)]
    pub struct DialogNode { pub dialog: Option<Entity> }
}

component! {
    /// Input of `luna.ui.dialog.v1` `remove_button`.
    #[derive(Default)]
    pub struct DialogButtonOf { pub dialog: Option<Entity>, pub button: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.dialog.v1` entries that add a button.
    #[derive(Default)]
    pub struct DialogButton { pub button: Option<Entity> }
}

component! {
    /// Output of `luna.ui.dialog.v1` `remove_button`.
    #[derive(Default)]
    pub struct DialogDone {}
}

luna_app::api_facade! {
    /// Typed calls into `luna.ui.dialog.v1`: a dialog's button row from any module.
    pub mod dialog_api = "luna.ui.dialog.v1" {
        0 => fn add_button(DialogAddButton) -> DialogButton;
        1 => fn add_cancel_button(DialogNode) -> DialogButton;
        2 => fn remove_button(DialogButtonOf) -> DialogDone;
    }
}

/// Provides `luna.ui.dialog.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide_api(include_str!("../../api/luna.ui.dialog.v1.json"), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, WRONG_PHASE};
    let is_dialog =
        |w: &World, e: Option<Entity>| e.filter(|&e| w.contains(e) && dialog_of(w, e).is_ok());
    let added = match call.entry {
        0 => {
            let Ok(i) = call.input::<DialogAddButton>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            let Some(d) = is_dialog(w, i.dialog) else {
                return NOT_FOUND;
            };
            let action = w.symbol_name(luna_ecs::Symbol(i.action)).unwrap_or("");
            let action = action.to_string();
            add_dialog_button(w, d, "", i.right != 0, &action)
        }
        1 => {
            let Ok(i) = call.input::<DialogNode>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            let Some(d) = is_dialog(w, i.dialog) else {
                return NOT_FOUND;
            };
            add_dialog_cancel_button(w, d, "")
        }
        _ => {
            let Ok(i) = call.input::<DialogButtonOf>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            let Some(d) = is_dialog(w, i.dialog) else {
                return NOT_FOUND;
            };
            let Some(b) = i.button.filter(|&b| w.contains(b)) else {
                return INVALID;
            };
            return match remove_dialog_button(w, d, b) {
                Ok(()) => call.output(&DialogDone {}),
                Err(_) => INVALID,
            };
        }
    };
    match added {
        Ok(b) => call.output(&DialogButton { button: Some(b) }),
        Err(_) => INVALID,
    }
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiDialog>();
    world.register::<UiDialogButton>();
}

/// Defines the kinds `accept_dialog` and `confirmation_dialog` when they are missing.
pub(crate) fn define_kinds(world: &mut World) {
    let root = UiRoot {
        kind: ROOT_WINDOW,
        layer: WINDOW_LAYER,
        ..UiRoot::default()
    };
    let hidden = UiCanvas {
        visible: false,
        ..UiCanvas::default()
    };
    // Godot's AcceptDialog: hidden, exclusive, sized to its content, kept below the title bar.
    let window = UiWindow {
        exclusive: true,
        wrap_controls: true,
        clamp_to_embedder: true,
        ..UiWindow::default()
    };
    if let Some(e) = kinds::define(world, "accept_dialog", "AcceptDialog") {
        world.insert(e, (root, window, hidden, UiDialog::default()));
    }
    if let Some(e) = kinds::define(world, "confirmation_dialog", "ConfirmationDialog") {
        let window = UiWindow {
            min_size: [200.0, 70.0],
            size: [200.0, 100.0],
            ..window
        };
        let dialog = UiDialog {
            with_cancel: true,
            ..UiDialog::default()
        };
        world.insert(e, (root, window, hidden, dialog));
    }
}

/// The theme items a dialog reads.
pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    world
        .get::<UiDialog>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "panel"),
                (DATA_CONSTANT, "buttons_separation"),
                (DATA_CONSTANT, "buttons_min_width"),
                (DATA_CONSTANT, "buttons_min_height"),
            ]
        })
}

fn dialog_of(world: &World, d: Entity) -> Result<UiDialog, String> {
    world
        .get::<UiDialog>(d)
        .copied()
        .filter(|_| world.get::<UiNode>(d).is_some())
        .ok_or_else(|| format!("entity {} is no dialog", d.to_bits()))
}

/// The part of `d` named `name`.
fn part(world: &World, d: Entity, name: &str) -> Option<Entity> {
    let name = world.symbol(name)?.0;
    tree::children(world, d).into_iter().find(|&k| {
        world
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(d) && p.part == name)
    })
}

/// The label showing the text of dialog `d` (Godot's `get_label`).
pub fn dialog_label(world: &World, d: Entity) -> Option<Entity> {
    part(world, d, MESSAGE_PART)
}

/// The panel drawing the background of dialog `d`.
pub fn dialog_background(world: &World, d: Entity) -> Option<Entity> {
    part(world, d, BACKGROUND_PART)
}

/// The buttons of dialog `d` in row order, left to right.
pub fn dialog_buttons(world: &World, d: Entity) -> Vec<Entity> {
    let Some(row) = part(world, d, BUTTONS_PART) else {
        return vec![];
    };
    let kids = tree::children(world, row).into_iter();
    kids.filter(|&b| {
        world
            .get::<UiDialogButton>(b)
            .is_some_and(|x| x.dialog == Some(d))
    })
    .collect()
}

fn with_role(world: &World, d: Entity, role: u8) -> Option<Entity> {
    dialog_buttons(world, d).into_iter().find(|&b| {
        world
            .get::<UiDialogButton>(b)
            .is_some_and(|x| x.role == role)
    })
}

/// The OK button of dialog `d` (Godot's `get_ok_button`).
pub fn dialog_ok_button(world: &World, d: Entity) -> Option<Entity> {
    with_role(world, d, DIALOG_BUTTON_OK)
}

/// The first Cancel button of dialog `d` (Godot's `get_cancel_button`).
pub fn dialog_cancel_button(world: &World, d: Entity) -> Option<Entity> {
    with_role(world, d, DIALOG_BUTTON_CANCEL)
}

/// Spawns a part of kind `kind` named `name` under dialog `d`, last or before `before`.
fn make_part(
    world: &mut World,
    d: Entity,
    kind: &str,
    name: &str,
    before: Option<Entity>,
) -> Entity {
    let p = spawn(world, kind, Some(d)).expect("a dialog is a node");
    if let Some(b) = before {
        world
            .move_before(p, b)
            .expect("a part moves among its dialog's children");
    }
    world.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    let part = world.intern(name).0;
    world.insert(
        p,
        (UiPart {
            owner: Some(d),
            part,
        },),
    );
    p
}

fn set_text(world: &mut World, e: Entity, text: &str) {
    let blob = world.register_blob(TEXT_BLOB);
    world.set_blob(e, blob, text.as_bytes().to_vec());
}

/// Makes the parts of dialog `d` unless it has its button row.
fn ensure_parts(world: &mut World, d: Entity) {
    if part(world, d, BUTTONS_PART).is_some() {
        return;
    }
    let first = tree::children(world, d).first().copied();
    make_part(world, d, "panel", BACKGROUND_PART, first);
    let label = make_part(world, d, "label", MESSAGE_PART, first);
    world.get_mut::<UiFocus>(label).unwrap().mode = FOCUS_ACCESSIBILITY;
    let row = make_part(world, d, "hbox", BUTTONS_PART, None);
    add_spacer(world, row, false).expect("the row is a box");
    let ok = spawn(world, "button", Some(row)).expect("the row is a node");
    set_text(world, ok, "OK");
    let spacer = add_spacer(world, row, false).expect("the row is a box");
    let button = UiDialogButton {
        dialog: Some(d),
        spacer: Some(spacer),
        action: 0,
        role: DIALOG_BUTTON_OK,
    };
    world.insert(ok, (button,));
    if world.get::<UiDialog>(d).is_some_and(|x| x.with_cancel) {
        add_dialog_cancel_button(world, d, "").expect("a dialog");
    }
}

fn add(
    world: &mut World,
    d: Entity,
    text: &str,
    right: bool,
    action: &str,
    role: u8,
) -> Result<Entity, String> {
    dialog_of(world, d)?;
    ensure_parts(world, d);
    let row = part(world, d, BUTTONS_PART).expect("the parts were made");
    let b = spawn(world, "button", Some(row))?;
    set_text(world, b, text);
    let spacer = if right {
        add_spacer(world, row, false)?
    } else {
        let first = tree::children(world, row)[0];
        world.move_before(b, first).map_err(|err| err.to_string())?;
        add_spacer(world, row, true)?
    };
    let action = if action.is_empty() {
        0
    } else {
        world.intern(action).0
    };
    let button = UiDialogButton {
        dialog: Some(d),
        spacer: Some(spacer),
        action,
        role,
    };
    world.insert(b, (button,));
    Ok(b)
}

/// Adds a button showing `text` to dialog `d`: first in the row, or last with `right`, beside a
/// spacer of its own. With an `action` its press makes the dialog emit `custom_action` (payload
/// the action, `item` the button). Godot's `add_button`.
pub fn add_dialog_button(
    world: &mut World,
    d: Entity,
    text: &str,
    right: bool,
    action: &str,
) -> Result<Entity, String> {
    add(world, d, text, right, action, DIALOG_BUTTON_OTHER)
}

/// Whether Cancel goes right of OK (`UiSettings::swap_cancel_ok`).
fn swap_cancel_ok(world: &World) -> bool {
    let s = world.find_singleton(UI);
    match s
        .and_then(|s| world.get::<UiSettings>(s))
        .map(|s| s.swap_cancel_ok)
    {
        Some(SWAP_CANCEL_OK_OK_FIRST) => true,
        Some(SWAP_CANCEL_OK_CANCEL_FIRST) => false,
        _ => cfg!(any(target_os = "windows", target_arch = "wasm32")),
    }
}

/// Adds a Cancel button showing `text` ("Cancel" when empty) to dialog `d`: first in the row, or
/// last when `UiSettings::swap_cancel_ok` puts OK first. Its press cancels the dialog. Godot's
/// `add_cancel_button`.
pub fn add_dialog_cancel_button(
    world: &mut World,
    d: Entity,
    text: &str,
) -> Result<Entity, String> {
    let text = if text.is_empty() { "Cancel" } else { text };
    let right = swap_cancel_ok(world);
    add(world, d, text, right, "", DIALOG_BUTTON_CANCEL)
}

/// Takes `button` out of the row of dialog `d`, leaving it without a parent, and despawns its
/// spacer. Fails for the OK button and for a button of another dialog. Godot's `remove_button`.
pub fn remove_dialog_button(world: &mut World, d: Entity, button: Entity) -> Result<(), String> {
    dialog_of(world, d)?;
    let b = world
        .get::<UiDialogButton>(button)
        .copied()
        .filter(|b| b.dialog == Some(d))
        .ok_or_else(|| format!("entity {} is no button of the dialog", button.to_bits()))?;
    if b.role == DIALOG_BUTTON_OK {
        return Err("the OK button cannot be removed".to_string());
    }
    if let Some(s) = b.spacer.filter(|&s| world.contains(s)) {
        world.despawn(s);
    }
    world.remove::<UiDialogButton>(button);
    world.detach(button).map_err(|err| err.to_string())
}

/// Before each layout: makes missing parts and keeps the label's text and wrapping, the
/// background's box, the buttons' minimum size and the spacers' visibility.
pub(crate) fn sync(world: &mut World) {
    // shortcut: every dialog is visited each frame; follow change logs when dialogs are many.
    let text = world.register_blob(TEXT_BLOB);
    for (d, dl) in all::<UiDialog>(world) {
        if world.get::<UiNode>(d).is_none() {
            continue;
        }
        ensure_parts(world, d);
        if let Some(label) = dialog_label(world, d) {
            let message = world.blob(d, text).unwrap_or_default().to_vec();
            if world.blob(label, text) != Some(&message[..]) {
                world.set_blob(label, text, message);
            }
            let old = *world.get::<UiLabel>(label).unwrap();
            let autowrap = if dl.autowrap {
                text::AUTOWRAP_WORD
            } else {
                text::AUTOWRAP_OFF
            };
            if old.autowrap != autowrap {
                world.insert(label, (UiLabel { autowrap, ..old },));
            }
        }
        if let Some(bg) = dialog_background(world, d) {
            let panel = style::resolve(world, d, DATA_STYLEBOX, "panel", "");
            style::set_override(world, bg, "panel", panel).expect("the background is a node");
        }
        let int = |w: &World, name| match style::resolve(w, d, DATA_CONSTANT, name, "") {
            ThemeValue::Constant(v) => v as f32,
            _ => 0.0,
        };
        let min = [
            int(world, "buttons_min_width"),
            int(world, "buttons_min_height"),
        ];
        for b in dialog_buttons(world, d) {
            if world.get::<UiPlace>(b).is_some_and(|p| p.min_size != min) {
                world.get_mut::<UiPlace>(b).unwrap().min_size = min;
            }
            let shown = world.get::<UiCanvas>(b).is_none_or(|c| c.visible);
            let spacer = world.get::<UiDialogButton>(b).and_then(|x| x.spacer);
            if let Some(s) = spacer
                && let Some(&c) = world.get::<UiCanvas>(s).filter(|c| c.visible != shown)
            {
                world.insert(
                    s,
                    (UiCanvas {
                        visible: shown,
                        ..c
                    },),
                );
            }
        }
    }
}

/// What a dialog's layout reads: its `panel` box's margins (left, top, right, bottom),
/// `buttons_separation`, and the minimum sizes of its button row and shown label.
#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub panel: [f32; 4],
    pub sep: f32,
    pub row: [f32; 2],
    pub label: Option<[f32; 2]>,
}

impl Dialog {
    pub fn of(world: &World, d: Entity) -> Dialog {
        let b = value(world, d, DATA_STYLEBOX, "panel").entity();
        let sb = b.and_then(|b| StyleBox::get(world, b));
        let shown = |e: &Entity| world.get::<UiCanvas>(*e).is_none_or(|c| c.visible);
        let row = part(world, d, BUTTONS_PART).filter(shown);
        Dialog {
            panel: std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s))),
            sep: value(world, d, DATA_CONSTANT, "buttons_separation").int() as f32,
            row: row.map_or([0.0; 2], |r| kid(world, r).bound_min()),
            label: dialog_label(world, d)
                .filter(shown)
                .map(|l| kid(world, l).bound_min()),
        }
    }

    /// The content's minimum (at least the row's width) above the row and the separation,
    /// inside the panel (Godot's `_get_contents_minimum_size`).
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        let mut c = largest(kids, |k| k.bound_min());
        if let Some(l) = self.label {
            c = [c[0].max(l[0]), c[1].max(l[1])];
        }
        let [l, t, r, b] = self.panel;
        let min = [
            c[0].max(self.row[0]) + l + r,
            c[1] + self.row[1] + self.sep + t + b,
        ];
        (min, min)
    }

    /// The content area: inside the panel, above the row and the separation.
    fn content(&self, size: [f32; 2]) -> UiRect {
        let [l, t, r, b] = self.panel;
        UiRect {
            position: [l, t],
            size: [size[0] - l - r, size[1] - t - b - self.row[1] - self.sep],
        }
    }

    /// Every content child gets the content area.
    pub fn slots(&self, size: [f32; 2], _: &Me, kids: &[Kid]) -> Vec<UiRect> {
        vec![self.content(size); kids.len()]
    }
}

/// The rects of dialog `d`'s parts in a dialog of `size`: the background over all of it, the
/// label over the content area, the row along the bottom inside the panel (Godot's
/// `_update_child_rects`).
pub(crate) fn place_parts(
    world: &World,
    d: Entity,
    dl: &Dialog,
    size: [f32; 2],
) -> Vec<(Entity, UiRect)> {
    let mut out = Vec::new();
    if let Some(bg) = dialog_background(world, d) {
        let all = UiRect {
            position: [0.0; 2],
            size,
        };
        out.push((bg, all));
    }
    if let Some(l) = dialog_label(world, d) {
        out.push((l, dl.content(size)));
    }
    if let Some(row) = part(world, d, BUTTONS_PART) {
        let [l, _, r, b] = dl.panel;
        let rect = UiRect {
            position: [l, size[1] - b - dl.row[1]],
            size: [size[0] - l - r, dl.row[1]],
        };
        out.push((row, rect));
    }
    out
}

fn signal(world: &mut World, kind: &str, cause: u32, d: Entity) {
    let ev = events::event(world, kind, cause, d);
    events::emit(world, ev, &[]);
}

/// Dialog `d` cancels: it emits `canceled` and, when shown, hides at the end of the frame
/// (Godot's `_cancel_pressed`).
fn cancel(world: &mut World, d: Entity, cause: u32) {
    if is_shown(world, d) {
        close_popup(world, d, HIDE_REASON_CANCELED);
    }
    signal(world, "canceled", cause, d);
}

/// Button `b` emitted `pressed`: OK hides its dialog (with `hide_on_ok`) and the dialog emits
/// `confirmed`; Cancel cancels it; a button with an action makes it emit `custom_action`.
/// Returns whether the press confirmed or canceled (the input is then handled).
pub(crate) fn pressed(world: &mut World, b: Entity, cause: u32) -> bool {
    let Some(x) = world.get::<UiDialogButton>(b).copied() else {
        return false;
    };
    let Some((d, dl)) = x.dialog.and_then(|d| Some((d, dialog_of(world, d).ok()?))) else {
        return false;
    };
    match x.role {
        DIALOG_BUTTON_OK => {
            if dl.hide_on_ok {
                hide_window(world, d).expect("a dialog is a window root");
            }
            signal(world, "confirmed", cause, d);
            true
        }
        DIALOG_BUTTON_CANCEL => {
            cancel(world, d, cause);
            true
        }
        _ => {
            if x.action != 0 {
                let mut ev = events::event(world, "custom_action", cause, d);
                ev.item = Some(b);
                let name = world.symbol_name(luna_ecs::Symbol(x.action));
                let name = name.unwrap_or("").as_bytes().to_vec();
                events::emit(world, ev, &name);
            }
            false
        }
    }
}

/// `ui_close_dialog` pressed while window `w` holds the window focus: a dialog that closes on
/// escape cancels. Returns whether it did (the key is then handled).
pub(crate) fn escape(world: &mut World, w: Entity, cause: u32) -> bool {
    let close = world.get::<UiDialog>(w).is_some_and(|d| d.close_on_escape);
    if close {
        cancel(world, w, cause);
    }
    close
}

/// A close request reached window `w`: a dialog cancels first.
pub(crate) fn close_requested(world: &mut World, w: Entity, cause: u32) {
    if world.get::<UiDialog>(w).is_some() {
        cancel(world, w, cause);
    }
}

/// Window `w` is being shown: a dialog makes its parts and its OK button takes the focus.
pub(crate) fn shown(world: &mut World, w: Entity) {
    if dialog_of(world, w).is_err() {
        return;
    }
    ensure_parts(world, w);
    if let Some(ok) = dialog_ok_button(world, w) {
        let _ = grab_focus(world, ok);
    }
    super::file_dialog::shown(world, w);
}

/// Root `root` took the window focus: shown non-exclusive popup dialogs whose parent window it
/// is cancel (Godot's `_parent_focused`).
pub(crate) fn parent_focused(world: &mut World, root: Entity, cause: u32) {
    for (d, _) in all::<UiDialog>(world) {
        let s = world.get::<UiWindowState>(d).copied().unwrap_or_default();
        let popup = world
            .get::<UiWindow>(d)
            .is_some_and(|w| !w.exclusive && w.flags & WINDOW_POPUP != 0);
        if popup && s.shown && !s.closing && parent_window(world, d) == Some(root) {
            cancel(world, d, cause);
        }
    }
}
