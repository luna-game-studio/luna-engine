//! The focus owner of each root, and focus taken by a click.

use luna_ecs::{Entity, World, component};

use super::hit;
use crate::events::{CAUSE_API, emit, event};
use crate::*;

/// `UiFocus::mode` values.
pub const FOCUS_NONE: u8 = 0;
pub const FOCUS_CLICK: u8 = 1;
pub const FOCUS_ALL: u8 = 2;
pub const FOCUS_ACCESSIBILITY: u8 = 3;

component! {
    /// On a root: the node holding its keyboard focus, and whether its focus style is hidden
    /// (focus taken by a click hides it unless `UiSettings::show_focus_on_pointer` is always).
    #[derive(Default)]
    pub struct UiWindowFocus { pub owner: Option<Entity>, pub hidden: bool }
}

/// The root of the tree `e` is in.
pub(crate) fn root_of(world: &World, e: Entity) -> Option<Entity> {
    let mut x = e;
    while let Some(p) = tree::parent(world, x) {
        x = p;
    }
    world.get::<UiRoot>(x).is_some().then_some(x)
}

/// The node holding the focus of `root`.
pub fn focus_owner(world: &World, root: Entity) -> Option<Entity> {
    world.get::<UiWindowFocus>(root).and_then(|f| f.owner)
}

pub(crate) fn set_state(world: &mut World, e: Entity, bits: u32, on: bool) {
    if let Some(s) = world.get::<UiState>(e) {
        let flags = if on { s.flags | bits } else { s.flags & !bits };
        if flags != s.flags {
            world.get_mut::<UiState>(e).unwrap().flags = flags;
        }
    }
}

/// Gives `e` the focus of its root (Godot: `Control::grab_focus`): the previous owner gets
/// `focus_exited`, the root `focus_changed` (`item` the new owner), then `e` gets
/// `focus_entered`. Fails when `e` is not in a root's tree or its focus mode is none.
pub fn grab_focus(world: &mut World, e: Entity) -> Result<(), String> {
    let mode = world.get::<UiFocus>(e).map_or(FOCUS_NONE, |f| f.mode);
    if mode == FOCUS_NONE {
        return Err(format!("entity {} cannot take focus", e.to_bits()));
    }
    grab(world, e, false, CAUSE_API)
}

/// Takes the focus of `e`'s root for `e`; `hide` asks for a hidden focus style (a click).
pub(crate) fn grab(world: &mut World, e: Entity, hide: bool, cause: u32) -> Result<(), String> {
    let root =
        root_of(world, e).ok_or_else(|| format!("entity {} is not in a UI tree", e.to_bits()))?;
    let hidden = hide && can_hide(world);
    let old = world
        .get::<UiWindowFocus>(root)
        .copied()
        .unwrap_or_default();
    if old.owner == Some(e) {
        set_hidden(world, root, e, hidden);
        return Ok(());
    }
    if let Some(prev) = old.owner {
        release(world, root, prev, cause);
    }
    world.insert(
        root,
        (UiWindowFocus {
            owner: Some(e),
            hidden,
        },),
    );
    let mut changed = event(world, "focus_changed", cause, root);
    changed.item = Some(e);
    emit(world, changed, &[]);
    set_state(world, e, STATE_FOCUSED, true);
    set_state(world, e, STATE_FOCUS_VISIBLE, !hidden);
    let entered = event(world, "focus_entered", cause, e);
    emit(world, entered, &[]);
    Ok(())
}

/// Whether a click may hide the focus style.
fn can_hide(world: &mut World) -> bool {
    let s = all::<UiSettings>(world)
        .first()
        .map(|(_, s)| s.show_focus_on_pointer);
    s.unwrap_or(1) < 2
}

fn set_hidden(world: &mut World, root: Entity, owner: Entity, hidden: bool) {
    if let Some(f) = world.get_mut::<UiWindowFocus>(root)
        && f.hidden != hidden
    {
        f.hidden = hidden;
        set_state(world, owner, STATE_FOCUS_VISIBLE, !hidden);
    }
}

/// `owner` loses the focus of `root` and gets `focus_exited`.
fn release(world: &mut World, root: Entity, owner: Entity, cause: u32) {
    world.insert(root, (UiWindowFocus::default(),));
    if world.contains(owner) {
        set_state(world, owner, STATE_FOCUSED | STATE_FOCUS_VISIBLE, false);
        let exited = event(world, "focus_exited", cause, owner);
        emit(world, exited, &[]);
    }
}

/// A left press on `pressed` focuses the first node from it up that takes focus on click, if
/// that node is hovered, stopping at a node that stops the mouse and at a top-level node.
pub(crate) fn click(world: &mut World, pressed: Entity, hovered: &[Entity], cause: u32) {
    let mut x = pressed;
    loop {
        let mode = world.get::<UiFocus>(x).map_or(FOCUS_NONE, |f| f.mode);
        if matches!(mode, FOCUS_CLICK | FOCUS_ALL) && hit::visible_in_tree(world, x) {
            if hovered.contains(&x) {
                let _ = grab(world, x, true, cause);
            }
            return;
        }
        if hit::filter(world, x) == MOUSE_STOP || hit::is_top(world, x) {
            return;
        }
        match tree::parent(world, x) {
            Some(p) if !hit::is_root(world, p) => x = p,
            _ => return,
        }
    }
}

/// A left press on no node hides the focus style of `root`'s owner.
pub(crate) fn click_away(world: &mut World, root: Entity) {
    if let Some(owner) = focus_owner(world, root)
        && can_hide(world)
    {
        set_hidden(world, root, owner, true);
    }
}

/// Releases the focus of each root whose owner left its tree or is hidden.
pub(crate) fn validate(world: &mut World, root: Entity, cause: u32) {
    if let Some(owner) = focus_owner(world, root)
        && hit::shown_in(world, owner) != Some(root)
    {
        release(world, root, owner, cause);
    }
}
