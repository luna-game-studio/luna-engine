use luna_ecs::{Entity, Registry, component};
use luna_i18n::{Text, msg};
use luna_platform_module::{INPUT_PRESSED, INPUT_REPEAT};
use luna_ui::text;
use luna_ui::widgets::button::{ACTION_MODE_BUTTON_PRESS, UiPressable};
use luna_ui::{
    CONSUMES, INITIAL_POSITION_CENTER, ROOT_WINDOW, UiCanvas, UiEvent, UiInputLog, UiRoot,
    UiWindow, WINDOW_LAYER, WINDOW_RESIZE_DISABLED,
};

use crate::{
    define, input_record, instances, mark_part, part, role, set_visible, signal, spawn_part,
};

pub const ACCEPT_DIALOG: &str = "luna.ui_kit.accept_dialog";
pub const CONFIRMATION_DIALOG: &str = "luna.ui_kit.confirmation_dialog";
pub const DIALOG_CONFIRMED: &str = "luna.ui_kit.dialog.confirmed";
pub const DIALOG_CANCELED: &str = "luna.ui_kit.dialog.canceled";
pub const DIALOG_CUSTOM_ACTION: &str = "luna.ui_kit.dialog.custom_action";

component! {
    /// A dialog window whose button row and message are built from basic UI nodes.
    pub struct UiDialog {
        pub hide_on_ok: bool,
        pub close_on_escape: bool,
        pub autowrap: bool,
    }
}

impl Default for UiDialog {
    fn default() -> Self {
        Self {
            hide_on_ok: true,
            close_on_escape: true,
            autowrap: false,
        }
    }
}

component! {
    /// An extra dialog button's action and the spacer that follows it.
    #[derive(Default)]
    pub struct UiDialogButton {
        pub spacer: Option<Entity>,
        pub action: u32,
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiDialogButton>();
    for kind in [ACCEPT_DIALOG, CONFIRMATION_DIALOG] {
        if let Some(definition) = define(registry, kind, "Window") {
            let root = UiRoot {
                kind: ROOT_WINDOW,
                layer: WINDOW_LAYER,
                ..UiRoot::default()
            };
            let window = UiWindow {
                size: [0.0; 2],
                flags: WINDOW_RESIZE_DISABLED,
                initial_position: INITIAL_POSITION_CENTER,
                exclusive: true,
                wrap_controls: true,
                ..UiWindow::default()
            };
            let canvas = UiCanvas {
                visible: false,
                ..UiCanvas::default()
            };
            registry.insert(
                definition,
                (
                    UiDialog::default(),
                    root,
                    window,
                    canvas,
                    luna_ui::UiPanelBox {},
                ),
            );
            role(registry, definition, "dialog");
        }
    }
}

pub fn spawn_accept_dialog(
    registry: &mut Registry,
    owner: Option<Entity>,
    message: impl Into<Text>,
) -> Result<Entity, String> {
    spawn(registry, owner, message, false)
}

pub fn spawn_confirmation_dialog(
    registry: &mut Registry,
    owner: Option<Entity>,
    message: impl Into<Text>,
) -> Result<Entity, String> {
    spawn(registry, owner, message, true)
}

fn spawn(
    registry: &mut Registry,
    owner: Option<Entity>,
    message: impl Into<Text>,
    confirmation: bool,
) -> Result<Entity, String> {
    if let Some(owner) = owner {
        luna_ui::tree::node(registry, owner)?;
    }
    let kind = if confirmation {
        CONFIRMATION_DIALOG
    } else {
        ACCEPT_DIALOG
    };
    let node = luna_ui::spawn(registry, kind, None)?;
    if let Some(owner) = owner {
        let host = registry.spawn_empty();
        registry
            .attach(host, owner, None)
            .map_err(|error| error.to_string())?;
        registry
            .attach(node, host, None)
            .map_err(|error| error.to_string())?;
        registry.get_mut::<UiWindow>(node).unwrap().owner = Some(owner);
    }
    let body = spawn_part(registry, node, node, "body", "vbox")?;
    let label = spawn_part(registry, node, body, "message", "label")?;
    text::set_text(registry, label, message);
    luna_ui::set_size_flags(
        registry,
        label,
        1,
        luna_ui::SIZE_FILL | luna_ui::SIZE_EXPAND,
    )?;
    let row = spawn_part(registry, node, body, "buttons", "hbox")?;
    registry.get_mut::<luna_ui::UiBox>(row).unwrap().separation = 8;
    let spacer = luna_ui::add_spacer(registry, row, false)?;
    mark_part(registry, node, spacer, "button_gap");
    let ok = add_button(registry, node, row, "ok", msg("ui_kit.dialog.ok"), 0)?;
    if confirmation {
        let cancel = add_button(
            registry,
            node,
            row,
            "cancel",
            msg("ui_kit.dialog.cancel"),
            0,
        )?;
        if !cfg!(any(target_os = "windows", target_arch = "wasm32")) {
            move_button_before(registry, cancel, ok)?;
        }
    }
    sync_one(registry, node, UiDialog::default());
    Ok(node)
}

fn add_button(
    registry: &mut Registry,
    dialog: Entity,
    row: Entity,
    name: &str,
    label: impl Into<Text>,
    action: u32,
) -> Result<Entity, String> {
    let button = spawn_part(registry, dialog, row, name, "button")?;
    text::set_text(registry, button, label);
    registry.get_mut::<UiPressable>(button).unwrap().action_mode = ACTION_MODE_BUTTON_PRESS;
    let spacer = luna_ui::add_spacer(registry, row, false)?;
    mark_part(registry, dialog, spacer, "button_gap");
    registry.insert(
        button,
        (
            UiInputLog {},
            UiDialogButton {
                spacer: Some(spacer),
                action,
            },
        ),
    );
    Ok(button)
}

fn move_button_before(
    registry: &mut Registry,
    button: Entity,
    before: Entity,
) -> Result<(), String> {
    registry
        .move_before(button, before)
        .map_err(|error| error.to_string())?;
    if let Some(spacer) = registry
        .get::<UiDialogButton>(button)
        .and_then(|button| button.spacer)
    {
        registry
            .move_before(spacer, before)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Adds a button whose press emits the dialog's custom action signal.
pub fn add_dialog_button(
    registry: &mut Registry,
    dialog: Entity,
    label: impl Into<Text>,
    action: &str,
    right: bool,
) -> Result<Entity, String> {
    let row = part(registry, dialog, "buttons").ok_or("the dialog has no button row")?;
    let first = registry
        .children(row)
        .find(|&child| registry.get::<UiDialogButton>(child).is_some());
    let action = registry.intern(action).0;
    let button = add_button(registry, dialog, row, "action", label, action)?;
    if !right && let Some(first) = first {
        move_button_before(registry, button, first)?;
    }
    if let Some(state) = registry.get::<UiDialog>(dialog).copied() {
        sync_one(registry, dialog, state);
    }
    Ok(button)
}

pub fn remove_dialog_button(
    registry: &mut Registry,
    dialog: Entity,
    button: Entity,
) -> Result<(), String> {
    let action = registry.symbol("action").map(|symbol| symbol.0);
    if !registry
        .get::<luna_ui::UiPart>(button)
        .is_some_and(|part| part.owner == Some(dialog) && Some(part.part) == action)
    {
        return Err("the button is not a custom action of this dialog".into());
    }
    if let Some(spacer) = registry
        .get::<UiDialogButton>(button)
        .and_then(|button| button.spacer)
    {
        registry.despawn(spacer);
    }
    registry.despawn(button);
    Ok(())
}

/// Centers this dialog and focuses its OK button.
pub fn show_dialog(registry: &mut Registry, dialog: Entity, size: [f32; 2]) -> Result<(), String> {
    let state = *registry
        .get::<UiDialog>(dialog)
        .ok_or("the node is no dialog")?;
    sync_one(registry, dialog, state);
    luna_ui::popup_centered(registry, dialog, size)?;
    if let Some(button) = part(registry, dialog, "ok") {
        luna_ui::grab_focus(registry, button)?;
    }
    Ok(())
}

fn cancel(registry: &mut Registry, dialog: Entity, cause: u32) {
    signal(registry, DIALOG_CANCELED, dialog, cause, None, [0; 2]);
    let _ = luna_ui::hide_window(registry, dialog);
}

pub(crate) fn window(registry: &mut Registry, dialog: Entity, event: UiEvent) {
    if registry.get::<UiDialog>(dialog).is_none() || !luna_ui::is_shown(registry, dialog) {
        return;
    }
    if event.kind == registry.intern("close_requested").0 {
        cancel(registry, dialog, event.cause);
    } else if event.kind == registry.intern("visibility_changed").0 {
        if luna_ui::focus_owner(registry, dialog).is_none()
            && let Some(button) = part(registry, dialog, "ok")
        {
            let _ = luna_ui::grab_focus(registry, button);
        }
    } else if event.kind == registry.intern("window_focus_exited").0
        && registry
            .get::<UiWindow>(dialog)
            .is_some_and(|window| !window.exclusive)
    {
        cancel(registry, dialog, event.cause);
    }
}

pub(crate) fn input(
    registry: &mut Registry,
    source: Entity,
    dialog: Entity,
    name: u32,
    event: UiEvent,
    payload: &[u8],
) {
    let Some(state) = registry.get::<UiDialog>(dialog).copied() else {
        return;
    };
    if !luna_ui::is_shown(registry, dialog) {
        return;
    }
    if event.kind == registry.intern("pressed").0 {
        if name == registry.intern("ok").0 {
            if state.hide_on_ok {
                let _ = luna_ui::hide_window(registry, dialog);
            }
            signal(
                registry,
                DIALOG_CONFIRMED,
                dialog,
                event.cause,
                Some(source),
                [0; 2],
            );
        } else if name == registry.intern("cancel").0 {
            cancel(registry, dialog, event.cause);
        } else if name == registry.intern("action").0
            && let Some(action) = registry
                .get::<UiDialogButton>(source)
                .map(|button| button.action)
        {
            signal(
                registry,
                DIALOG_CUSTOM_ACTION,
                dialog,
                event.cause,
                Some(source),
                [i64::from(action), 0],
            );
        }
    } else if state.close_on_escape
        && let Some(input) = input_record(registry, event, payload)
        && input.flags & (INPUT_PRESSED | INPUT_REPEAT) == INPUT_PRESSED
        && luna_ui::input_matches(registry, &input, "ui_cancel", true)
    {
        cancel(registry, dialog, event.cause);
    }
}

fn sync_one(registry: &mut Registry, node: Entity, state: UiDialog) {
    if let Some(label) = part(registry, node, "message") {
        let wrap = if state.autowrap {
            text::AUTOWRAP_WORD
        } else {
            text::AUTOWRAP_OFF
        };
        if registry
            .get::<text::UiLabel>(label)
            .is_some_and(|label| label.autowrap != wrap)
        {
            registry.get_mut::<text::UiLabel>(label).unwrap().autowrap = wrap;
        }
    }
    let Some(row) = part(registry, node, "buttons") else {
        return;
    };
    let consumes = registry.register_blob(CONSUMES);
    let actions = if state.close_on_escape {
        "ui_cancel"
    } else {
        ""
    };
    let buttons = registry
        .children(row)
        .filter_map(|button| {
            registry
                .get::<UiDialogButton>(button)
                .map(|config| (button, *config))
        })
        .collect::<Vec<_>>();
    for (button, config) in buttons {
        if registry.blob(button, consumes).unwrap_or_default() != actions.as_bytes() {
            registry.set_blob(button, consumes, actions.as_bytes().to_vec());
        }
        if let Some(spacer) = config.spacer {
            let visible = registry
                .get::<UiCanvas>(button)
                .is_none_or(|canvas| canvas.visible);
            set_visible(registry, spacer, visible);
        }
    }
}

pub(crate) fn sync(registry: &mut Registry) {
    for (node, state) in instances::<UiDialog>(registry) {
        sync_one(registry, node, state);
    }
}
