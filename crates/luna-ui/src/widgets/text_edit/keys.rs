//! Keys, typed text and the IME on a focused text edit (Godot's TextEdit `gui_input` for keys).

use luna_ecs::{Entity, World};
use luna_platform::InputEvent as Device;
use luna_platform_module::InputEvent;

/// What the keys keep between frames.
#[derive(Default)]
pub(crate) struct KeyState {
    /// When the text last changed (seconds); the idle timer closes the typing undo step 3 s
    /// later.
    pub last_edit: Option<f64>,
}

/// A key, text or IME record delivered to focused text edit `e`; returns whether it took the
/// record.
pub(crate) fn key(
    world: &mut World,
    e: Entity,
    r: &InputEvent,
    payload: &[u8],
    ev: Option<&Device>,
    apple: bool,
) -> bool {
    let _ = (world, e, r, payload, ev, apple);
    false
}

/// Per frame before layout: the idle timer closing the typing undo step.
pub(crate) fn tick(world: &mut World, e: Entity) {
    let _ = (world, e);
}

/// Commits text edit `e`'s composition, if any.
pub(crate) fn apply_ime(world: &mut World, e: Entity) {
    let _ = (world, e);
}

/// Whether text edit `e` is composing text.
pub(crate) fn has_ime(world: &World, e: Entity) -> bool {
    let _ = (world, e);
    false
}

/// Cut, copy or paste (`MENU_*`) on text edit `e` through the platform clipboard.
pub(crate) fn clipboard_option(world: &mut World, e: Entity, option: u32, cause: u32) {
    let _ = (world, e, option, cause);
}
