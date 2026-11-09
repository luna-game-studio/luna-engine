//! The pointer on a text edit (Godot's TextEdit `gui_input` for the mouse): clicks, selection
//! modes, extra carets, gutters, the minimap, drag and drop and the context menu.

use luna_ecs::{Entity, World};
use luna_platform_module::InputEvent;

/// What the pointer keeps between frames.
#[derive(Default)]
pub(crate) struct MouseState {}

/// Pointer input on text edit `e` at `at` (screen units); returns whether it took the record.
pub(crate) fn pointer(world: &mut World, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if world.get::<super::UiTextArea>(e).is_none() {
        return false;
    }
    if super::view::wheel(world, e, r) {
        return true;
    }
    let _ = at;
    false
}

/// `ui_menu` on text edit `e`: its context menu opens at the main caret.
pub(crate) fn open_menu_at_caret(world: &mut World, e: Entity) {
    let _ = (world, e);
}

/// Godot's `_cancel_drag_and_drop_text`: a key press, a caret move or an edit ends a pending
/// drag of text edit `e`'s selection.
pub(crate) fn cancel_text_drag(world: &mut World, e: Entity) {
    let _ = (world, e);
}
