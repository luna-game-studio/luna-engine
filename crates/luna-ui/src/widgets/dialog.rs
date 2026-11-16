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

use luna_ecs::{Entity, Registry, component};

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

luna_app::api! {
    /// Typed calls into `luna.ui.dialog.v1`: a dialog's button row from any module.
    pub mod dialog_api = "luna.ui.dialog.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn add_button(DialogAddButton) -> DialogButton;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn add_cancel_button(DialogNode) -> DialogButton;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn remove_button(DialogButtonOf) -> DialogDone;
    }
}

/// Provides `luna.ui.dialog.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(dialog_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, WRONG_PHASE};
    let is_dialog =
        |w: &Registry, e: Option<Entity>| e.filter(|&e| w.contains(e) && dialog_of(w, e).is_ok());
    let added = match call.entry {
        0 => {
            let Ok(i) = call.input::<DialogAddButton>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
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
            let Some(w) = call.registry.write() else {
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
            let Some(w) = call.registry.write() else {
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

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiDialog>();
    registry.register::<UiDialogButton>();
}

/// Defines the kinds `accept_dialog` and `confirmation_dialog` when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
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
    if let Some(e) = kinds::define(registry, "accept_dialog", "AcceptDialog") {
        registry.insert(e, (root, window, hidden, UiDialog::default()));
    }
    if let Some(e) = kinds::define(registry, "confirmation_dialog", "ConfirmationDialog") {
        let window = UiWindow {
            min_size: [200.0, 70.0],
            size: [200.0, 100.0],
            ..window
        };
        let dialog = UiDialog {
            with_cancel: true,
            ..UiDialog::default()
        };
        registry.insert(e, (root, window, hidden, dialog));
    }
}

/// The theme items a dialog reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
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

fn dialog_of(registry: &Registry, d: Entity) -> Result<UiDialog, String> {
    registry
        .get::<UiDialog>(d)
        .copied()
        .filter(|_| registry.get::<UiNode>(d).is_some())
        .ok_or_else(|| format!("entity {} is no dialog", d.to_bits()))
}

/// The part of `d` named `name`.
fn part(registry: &Registry, d: Entity, name: &str) -> Option<Entity> {
    let name = registry.symbol(name)?.0;
    tree::children(registry, d).into_iter().find(|&k| {
        registry
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(d) && p.part == name)
    })
}

/// The label showing the text of dialog `d` (Godot's `get_label`).
pub fn dialog_label(registry: &Registry, d: Entity) -> Option<Entity> {
    part(registry, d, MESSAGE_PART)
}

/// The panel drawing the background of dialog `d`.
pub fn dialog_background(registry: &Registry, d: Entity) -> Option<Entity> {
    part(registry, d, BACKGROUND_PART)
}

/// The buttons of dialog `d` in row order, left to right.
pub fn dialog_buttons(registry: &Registry, d: Entity) -> Vec<Entity> {
    let Some(row) = part(registry, d, BUTTONS_PART) else {
        return vec![];
    };
    let kids = tree::children(registry, row).into_iter();
    kids.filter(|&b| {
        registry
            .get::<UiDialogButton>(b)
            .is_some_and(|x| x.dialog == Some(d))
    })
    .collect()
}

fn with_role(registry: &Registry, d: Entity, role: u8) -> Option<Entity> {
    dialog_buttons(registry, d).into_iter().find(|&b| {
        registry
            .get::<UiDialogButton>(b)
            .is_some_and(|x| x.role == role)
    })
}

/// The OK button of dialog `d` (Godot's `get_ok_button`).
pub fn dialog_ok_button(registry: &Registry, d: Entity) -> Option<Entity> {
    with_role(registry, d, DIALOG_BUTTON_OK)
}

/// The first Cancel button of dialog `d` (Godot's `get_cancel_button`).
pub fn dialog_cancel_button(registry: &Registry, d: Entity) -> Option<Entity> {
    with_role(registry, d, DIALOG_BUTTON_CANCEL)
}

/// Spawns a part of kind `kind` named `name` under dialog `d`, last or before `before`.
fn make_part(
    registry: &mut Registry,
    d: Entity,
    kind: &str,
    name: &str,
    before: Option<Entity>,
) -> Entity {
    let p = spawn(registry, kind, Some(d)).expect("a dialog is a node");
    if let Some(b) = before {
        registry
            .move_before(p, b)
            .expect("a part moves among its dialog's children");
    }
    registry.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    let part = registry.intern(name).0;
    registry.insert(
        p,
        (UiPart {
            owner: Some(d),
            part,
        },),
    );
    p
}

/// Makes the parts of dialog `d` unless it has its button row.
fn ensure_parts(registry: &mut Registry, d: Entity) {
    if part(registry, d, BUTTONS_PART).is_some() {
        return;
    }
    let first = tree::children(registry, d).first().copied();
    make_part(registry, d, "panel", BACKGROUND_PART, first);
    let label = make_part(registry, d, "label", MESSAGE_PART, first);
    registry.get_mut::<UiFocus>(label).unwrap().mode = FOCUS_ACCESSIBILITY;
    let row = make_part(registry, d, "hbox", BUTTONS_PART, None);
    add_spacer(registry, row, false).expect("the row is a box");
    let ok = spawn(registry, "button", Some(row)).expect("the row is a node");
    text::set_text(registry, ok, luna_i18n::msg("ui.dialog.ok"));
    let spacer = add_spacer(registry, row, false).expect("the row is a box");
    let button = UiDialogButton {
        dialog: Some(d),
        spacer: Some(spacer),
        action: 0,
        role: DIALOG_BUTTON_OK,
    };
    registry.insert(ok, (button,));
    if registry.get::<UiDialog>(d).is_some_and(|x| x.with_cancel) {
        add_dialog_cancel_button(registry, d, "").expect("a dialog");
    }
}

fn add(
    registry: &mut Registry,
    d: Entity,
    text: luna_i18n::Text,
    right: bool,
    action: &str,
    role: u8,
) -> Result<Entity, String> {
    dialog_of(registry, d)?;
    ensure_parts(registry, d);
    let row = part(registry, d, BUTTONS_PART).expect("the parts were made");
    let b = spawn(registry, "button", Some(row))?;
    text::set_text(registry, b, text);
    let spacer = if right {
        add_spacer(registry, row, false)?
    } else {
        let first = tree::children(registry, row)[0];
        registry
            .move_before(b, first)
            .map_err(|err| err.to_string())?;
        add_spacer(registry, row, true)?
    };
    let action = if action.is_empty() {
        0
    } else {
        registry.intern(action).0
    };
    let button = UiDialogButton {
        dialog: Some(d),
        spacer: Some(spacer),
        action,
        role,
    };
    registry.insert(b, (button,));
    Ok(b)
}

/// Adds a button showing `text` to dialog `d`: first in the row, or last with `right`, beside a
/// spacer of its own. With an `action` its press makes the dialog emit `custom_action` (payload
/// the action, `item` the button). Godot's `add_button`.
pub fn add_dialog_button(
    registry: &mut Registry,
    d: Entity,
    text: &str,
    right: bool,
    action: &str,
) -> Result<Entity, String> {
    add(registry, d, text.into(), right, action, DIALOG_BUTTON_OTHER)
}

/// Whether Cancel goes right of OK (`UiSettings::swap_cancel_ok`).
fn swap_cancel_ok(registry: &Registry) -> bool {
    let s = registry.find_singleton(UI);
    match s
        .and_then(|s| registry.get::<UiSettings>(s))
        .map(|s| s.swap_cancel_ok)
    {
        Some(SWAP_CANCEL_OK_OK_FIRST) => true,
        Some(SWAP_CANCEL_OK_CANCEL_FIRST) => false,
        _ => cfg!(any(target_os = "windows", target_arch = "wasm32")),
    }
}

/// Adds a Cancel button showing `text` (`ui.dialog.cancel` when empty) to dialog `d`: first in the row, or
/// last when `UiSettings::swap_cancel_ok` puts OK first. Its press cancels the dialog. Godot's
/// `add_cancel_button`.
pub fn add_dialog_cancel_button(
    registry: &mut Registry,
    d: Entity,
    text: impl Into<luna_i18n::Text>,
) -> Result<Entity, String> {
    let text = match text.into() {
        luna_i18n::Text::Plain(s) if s.is_empty() => luna_i18n::msg("ui.dialog.cancel").into(),
        t => t,
    };
    let right = swap_cancel_ok(registry);
    add(registry, d, text, right, "", DIALOG_BUTTON_CANCEL)
}

/// Takes `button` out of the row of dialog `d`, leaving it without a parent, and despawns its
/// spacer. Fails for the OK button and for a button of another dialog. Godot's `remove_button`.
pub fn remove_dialog_button(
    registry: &mut Registry,
    d: Entity,
    button: Entity,
) -> Result<(), String> {
    dialog_of(registry, d)?;
    let b = registry
        .get::<UiDialogButton>(button)
        .copied()
        .filter(|b| b.dialog == Some(d))
        .ok_or_else(|| format!("entity {} is no button of the dialog", button.to_bits()))?;
    if b.role == DIALOG_BUTTON_OK {
        return Err("the OK button cannot be removed".to_string());
    }
    if let Some(s) = b.spacer.filter(|&s| registry.contains(s)) {
        registry.despawn(s);
    }
    registry.remove::<UiDialogButton>(button);
    registry.detach(button).map_err(|err| err.to_string())
}

/// Before each layout: makes missing parts and keeps the label's text and wrapping, the
/// background's box, the buttons' minimum size and the spacers' visibility.
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every dialog is visited each frame; follow change logs when dialogs are many.
    let text = registry.register_blob(TEXT_BLOB);
    for (d, dl) in all::<UiDialog>(registry) {
        if registry.get::<UiNode>(d).is_none() {
            continue;
        }
        ensure_parts(registry, d);
        if let Some(label) = dialog_label(registry, d) {
            let message = text::shown(registry, d).into_bytes();
            if registry.blob(label, text) != Some(&message[..]) {
                registry.set_blob(label, text, message);
            }
            let old = *registry.get::<UiLabel>(label).unwrap();
            let autowrap = if dl.autowrap {
                text::AUTOWRAP_WORD
            } else {
                text::AUTOWRAP_OFF
            };
            if old.autowrap != autowrap {
                registry.insert(label, (UiLabel { autowrap, ..old },));
            }
        }
        if let Some(bg) = dialog_background(registry, d) {
            let panel = style::resolve(registry, d, DATA_STYLEBOX, "panel", "");
            style::set_override(registry, bg, "panel", panel).expect("the background is a node");
        }
        let int = |w: &Registry, name| match style::resolve(w, d, DATA_CONSTANT, name, "") {
            ThemeValue::Constant(v) => v as f32,
            _ => 0.0,
        };
        let min = [
            int(registry, "buttons_min_width"),
            int(registry, "buttons_min_height"),
        ];
        for b in dialog_buttons(registry, d) {
            if registry
                .get::<UiPlace>(b)
                .is_some_and(|p| p.min_size != min)
            {
                registry.get_mut::<UiPlace>(b).unwrap().min_size = min;
            }
            let shown = registry.get::<UiCanvas>(b).is_none_or(|c| c.visible);
            let spacer = registry.get::<UiDialogButton>(b).and_then(|x| x.spacer);
            if let Some(s) = spacer
                && let Some(&c) = registry.get::<UiCanvas>(s).filter(|c| c.visible != shown)
            {
                registry.insert(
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
    pub fn of(registry: &Registry, d: Entity) -> Dialog {
        let b = value(registry, d, DATA_STYLEBOX, "panel").entity();
        let sb = b.and_then(|b| StyleBox::get(registry, b));
        let shown = |e: &Entity| registry.get::<UiCanvas>(*e).is_none_or(|c| c.visible);
        let row = part(registry, d, BUTTONS_PART).filter(shown);
        Dialog {
            panel: std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s))),
            sep: value(registry, d, DATA_CONSTANT, "buttons_separation").int() as f32,
            row: row.map_or([0.0; 2], |r| kid(registry, r).bound_min()),
            label: dialog_label(registry, d)
                .filter(shown)
                .map(|l| kid(registry, l).bound_min()),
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
    registry: &Registry,
    d: Entity,
    dl: &Dialog,
    size: [f32; 2],
) -> Vec<(Entity, UiRect)> {
    let mut out = Vec::new();
    if let Some(bg) = dialog_background(registry, d) {
        let all = UiRect {
            position: [0.0; 2],
            size,
        };
        out.push((bg, all));
    }
    if let Some(l) = dialog_label(registry, d) {
        out.push((l, dl.content(size)));
    }
    if let Some(row) = part(registry, d, BUTTONS_PART) {
        let [l, _, r, b] = dl.panel;
        let rect = UiRect {
            position: [l, size[1] - b - dl.row[1]],
            size: [size[0] - l - r, dl.row[1]],
        };
        out.push((row, rect));
    }
    out
}

fn signal(registry: &mut Registry, kind: &str, cause: u32, d: Entity) {
    let ev = events::event(registry, kind, cause, d);
    events::emit(registry, ev, &[]);
}

/// Dialog `d` cancels: it emits `canceled` and, when shown, hides at the end of the frame
/// (Godot's `_cancel_pressed`).
fn cancel(registry: &mut Registry, d: Entity, cause: u32) {
    if is_shown(registry, d) {
        close_popup(registry, d, HIDE_REASON_CANCELED);
    }
    signal(registry, "canceled", cause, d);
}

/// Button `b` emitted `pressed`: OK hides its dialog (with `hide_on_ok`) and the dialog emits
/// `confirmed`; Cancel cancels it; a button with an action makes it emit `custom_action`.
/// Returns whether the press confirmed or canceled (the input is then handled).
pub(crate) fn pressed(registry: &mut Registry, b: Entity, cause: u32) -> bool {
    let Some(x) = registry.get::<UiDialogButton>(b).copied() else {
        return false;
    };
    let Some((d, dl)) = x
        .dialog
        .and_then(|d| Some((d, dialog_of(registry, d).ok()?)))
    else {
        return false;
    };
    match x.role {
        DIALOG_BUTTON_OK => {
            if dl.hide_on_ok {
                hide_window(registry, d).expect("a dialog is a window root");
            }
            signal(registry, "confirmed", cause, d);
            true
        }
        DIALOG_BUTTON_CANCEL => {
            cancel(registry, d, cause);
            true
        }
        _ => {
            if x.action != 0 {
                let mut ev = events::event(registry, "custom_action", cause, d);
                ev.item = Some(b);
                let name = registry.symbol_name(luna_ecs::Symbol(x.action));
                let name = name.unwrap_or("").as_bytes().to_vec();
                events::emit(registry, ev, &name);
            }
            false
        }
    }
}

/// `ui_close_dialog` pressed while window `w` holds the window focus: a dialog that closes on
/// escape cancels. Returns whether it did (the key is then handled).
pub(crate) fn escape(registry: &mut Registry, w: Entity, cause: u32) -> bool {
    let close = registry
        .get::<UiDialog>(w)
        .is_some_and(|d| d.close_on_escape);
    if close {
        cancel(registry, w, cause);
    }
    close
}

/// A close request reached window `w`: a dialog cancels first.
pub(crate) fn close_requested(registry: &mut Registry, w: Entity, cause: u32) {
    if registry.get::<UiDialog>(w).is_some() {
        cancel(registry, w, cause);
    }
}

/// Window `w` is being shown: a dialog makes its parts and its OK button takes the focus.
pub(crate) fn shown(registry: &mut Registry, w: Entity) {
    if dialog_of(registry, w).is_err() {
        return;
    }
    ensure_parts(registry, w);
    if let Some(ok) = dialog_ok_button(registry, w) {
        let _ = grab_focus(registry, ok);
    }
    super::file_dialog::shown(registry, w);
}

/// Root `root` took the window focus: shown non-exclusive popup dialogs whose parent window it
/// is cancel (Godot's `_parent_focused`).
pub(crate) fn parent_focused(registry: &mut Registry, root: Entity, cause: u32) {
    for (d, _) in all::<UiDialog>(registry) {
        let s = registry
            .get::<UiWindowState>(d)
            .copied()
            .unwrap_or_default();
        let popup = registry
            .get::<UiWindow>(d)
            .is_some_and(|w| !w.exclusive && w.flags & WINDOW_POPUP != 0);
        if popup && s.shown && !s.closing && parent_window(registry, d) == Some(root) {
            cancel(registry, d, cause);
        }
    }
}
