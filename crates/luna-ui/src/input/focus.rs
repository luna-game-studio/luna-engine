//! The focus owner of each root, and focus taken by a click.

use luna_ecs::{Entity, Registry, component};

use super::hit;
use crate::events::{CAUSE_API, emit, event};
use crate::*;

/// `UiFocus::mode` values.
pub const FOCUS_NONE: u8 = 0;
pub const FOCUS_CLICK: u8 = 1;
pub const FOCUS_ALL: u8 = 2;
pub const FOCUS_ACCESSIBILITY: u8 = 3;

/// `UiFocus::behavior_recursive` values: the parent's (a root's children: enabled), focus off
/// for the subtree (its nodes act as focus mode none), on for the subtree.
pub const FOCUS_BEHAVIOR_INHERITED: u8 = 0;
pub const FOCUS_BEHAVIOR_DISABLED: u8 = 1;
pub const FOCUS_BEHAVIOR_ENABLED: u8 = 2;

component! {
    /// On a root: the node holding its keyboard focus, and whether its focus style is hidden
    /// (focus taken by a click hides it unless `UiSettings::show_focus_on_pointer` is always).
    #[derive(Default)]
    pub struct UiWindowFocus { pub owner: Option<Entity>, pub hidden: bool }
}

/// The root of the tree `e` is in.
pub(crate) fn root_of(registry: &Registry, e: Entity) -> Option<Entity> {
    let mut x = e;
    while let Some(p) = tree::parent(registry, x) {
        x = p;
    }
    registry.get::<UiRoot>(x).is_some().then_some(x)
}

/// Whether `a` is a UI ancestor of `b`.
pub(crate) fn is_ancestor(registry: &Registry, a: Entity, b: Entity) -> bool {
    let mut x = b;
    while let Some(p) = tree::parent(registry, x) {
        if p == a {
            return true;
        }
        x = p;
    }
    false
}

/// The node holding the focus of `root`.
pub fn focus_owner(registry: &Registry, root: Entity) -> Option<Entity> {
    registry.get::<UiWindowFocus>(root).and_then(|f| f.owner)
}

pub(crate) fn set_state(registry: &mut Registry, e: Entity, bits: u32, on: bool) {
    if let Some(s) = registry.get::<UiState>(e) {
        let flags = if on { s.flags | bits } else { s.flags & !bits };
        if flags != s.flags {
            registry.get_mut::<UiState>(e).unwrap().flags = flags;
        }
    }
}

/// The focus mode of `e` with `behavior_recursive` applied: none where the behavior is
/// disabled for its subtree (Godot: `get_focus_mode_with_override`).
pub(crate) fn mode(registry: &Registry, e: Entity) -> u8 {
    let mut x = e;
    loop {
        match registry
            .get::<UiFocus>(x)
            .map_or(0, |f| f.behavior_recursive)
        {
            FOCUS_BEHAVIOR_DISABLED => return FOCUS_NONE,
            FOCUS_BEHAVIOR_ENABLED => break,
            _ => match tree::parent(registry, x) {
                Some(p) if !hit::is_root(registry, p) => x = p,
                _ => break,
            },
        }
    }
    registry.get::<UiFocus>(e).map_or(FOCUS_NONE, |f| f.mode)
}

/// Whether keyboard navigation stops at `e`: focus mode all, or accessibility while a screen
/// reader is attached.
pub(crate) fn navigable(registry: &Registry, e: Entity) -> bool {
    match mode(registry, e) {
        FOCUS_ALL => true,
        FOCUS_ACCESSIBILITY => crate::a11y::reader_active(registry),
        _ => false,
    }
}

/// Gives `e` the focus of its root (Godot: `Control::grab_focus`): the previous owner gets
/// `focus_exited`, the root `focus_changed` (`item` the new owner), then `e` gets
/// `focus_entered`. Fails when `e` is not in a root's tree or its focus mode (with
/// `behavior_recursive` applied) is none, or accessibility while no screen reader is attached.
pub fn grab_focus(registry: &mut Registry, e: Entity) -> Result<(), String> {
    if !matches!(mode(registry, e), FOCUS_CLICK | FOCUS_ALL) && !navigable(registry, e) {
        return Err(format!("entity {} cannot take focus", e.to_bits()));
    }
    grab(registry, e, false, CAUSE_API)
}

/// Takes the focus from `e` if it holds it; `e` gets `focus_exited` (Godot:
/// `Control::release_focus`).
pub fn release_focus(registry: &mut Registry, e: Entity) {
    if let Some(root) = root_of(registry, e)
        && focus_owner(registry, root) == Some(e)
    {
        release(registry, root, e, CAUSE_API);
    }
}

/// Takes the focus of `e`'s root for `e`; `hide` asks for a hidden focus style (a click).
pub(crate) fn grab(
    registry: &mut Registry,
    e: Entity,
    hide: bool,
    cause: u32,
) -> Result<(), String> {
    let root = root_of(registry, e)
        .ok_or_else(|| format!("entity {} is not in a UI tree", e.to_bits()))?;
    let hidden = hide && can_hide(registry);
    let old = registry
        .get::<UiWindowFocus>(root)
        .copied()
        .unwrap_or_default();
    if old.owner == Some(e) {
        set_hidden(registry, root, e, hidden);
        return Ok(());
    }
    if let Some(prev) = old.owner {
        release(registry, root, prev, cause);
    }
    // Screen roots share the window's one focus owner.
    if registry
        .get::<UiRoot>(root)
        .is_some_and(|r| r.kind == ROOT_SCREEN)
    {
        for other in hit::screens(registry) {
            if let Some(o) = focus_owner(registry, other).filter(|_| other != root) {
                release(registry, other, o, cause);
            }
        }
    }
    registry.insert(
        root,
        (UiWindowFocus {
            owner: Some(e),
            hidden,
        },),
    );
    let mut changed = event(registry, "focus_changed", cause, root);
    changed.item = Some(e);
    emit(registry, changed, &[]);
    set_state(registry, e, STATE_FOCUSED, true);
    set_state(registry, e, STATE_FOCUS_VISIBLE, !hidden);
    let entered = event(registry, "focus_entered", cause, e);
    emit(registry, entered, &[]);
    widgets::line_edit::focus_entered(registry, e, cause);
    Ok(())
}

/// Whether a click may hide the focus style.
fn can_hide(registry: &mut Registry) -> bool {
    let s = all::<UiSettings>(registry)
        .first()
        .map(|(_, s)| s.show_focus_on_pointer);
    s.unwrap_or(1) < 2
}

pub(crate) fn set_hidden(registry: &mut Registry, root: Entity, owner: Entity, hidden: bool) {
    if let Some(f) = registry.get_mut::<UiWindowFocus>(root)
        && f.hidden != hidden
    {
        f.hidden = hidden;
        set_state(registry, owner, STATE_FOCUS_VISIBLE, !hidden);
    }
}

/// `owner` loses the focus of `root` and gets `focus_exited`.
fn release(registry: &mut Registry, root: Entity, owner: Entity, cause: u32) {
    registry.insert(root, (UiWindowFocus::default(),));
    if registry.contains(owner) {
        set_state(registry, owner, STATE_FOCUSED | STATE_FOCUS_VISIBLE, false);
        widgets::panner::focus_exited(registry, owner);
        let exited = event(registry, "focus_exited", cause, owner);
        emit(registry, exited, &[]);
        widgets::line_edit::focus_exited(registry, owner, cause);
        widgets::text_edit::focus_exited(registry, owner);
        widgets::button::end_press(registry, owner, cause);
    }
}

/// A left press on `pressed` focuses the first node from it up that takes focus on click, if
/// that node is hovered, stopping at a node that stops the mouse and at a top-level node. In a
/// root a sub-viewport host shows, the host's tree is clicked too, from the host.
pub(crate) fn click(registry: &mut Registry, pressed: Entity, hovered: &[Entity], cause: u32) {
    let mut x = pressed;
    loop {
        if matches!(mode(registry, x), FOCUS_CLICK | FOCUS_ALL) && hit::visible_in_tree(registry, x)
        {
            if hovered.contains(&x) {
                let _ = grab(registry, x, true, cause);
            }
            break;
        }
        if hit::filter(registry, x) == MOUSE_STOP || hit::is_top(registry, x) {
            break;
        }
        match tree::parent(registry, x) {
            Some(p) if !hit::is_root(registry, p) => x = p,
            _ => break,
        }
    }
    if let Some(h) = widgets::subviewport::tree_host(registry, pressed) {
        click(registry, h, hovered, cause);
    }
}

/// A left press on no node hides the focus style of `root`'s owner.
pub(crate) fn click_away(registry: &mut Registry, root: Entity) {
    if let Some(owner) = focus_owner(registry, root)
        && can_hide(registry)
    {
        set_hidden(registry, root, owner, true);
    }
}

/// Releases the focus of `root` when its owner left its tree, is hidden or can no longer take
/// focus.
pub(crate) fn validate(registry: &mut Registry, root: Entity, cause: u32) {
    if let Some(owner) = focus_owner(registry, root)
        && (hit::shown_in(registry, owner) != Some(root) || mode(registry, owner) == FOCUS_NONE)
    {
        release(registry, root, owner, cause);
    }
}

component! {
    /// Input of the `luna.ui.focus.v1` entries.
    #[derive(Default)]
    pub struct FocusNode { pub node: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.focus.v1` entries.
    #[derive(Default)]
    pub struct FocusDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.focus.v1`: grabbing and releasing the keyboard focus from any
    /// module.
    pub mod focus_api = "luna.ui.focus.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn grab(FocusNode) -> FocusDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK)]
            fn release(FocusNode) -> FocusDone;
    }
}

/// Provides `luna.ui.focus.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(focus_api::table(), |call| {
        use luna_abi::status;
        let (Ok(FocusNode { node }), Some(w)) = (call.input::<FocusNode>(), call.registry.write())
        else {
            return status::INVALID;
        };
        let Some(node) = node.filter(|&n| w.contains(n)) else {
            return status::NOT_FOUND;
        };
        let done = if call.entry == 0 {
            if root_of(w, node).is_none() {
                return status::NOT_FOUND;
            }
            grab_focus(w, node).is_ok()
        } else {
            release_focus(w, node);
            true
        };
        if done {
            call.output(&FocusDone {})
        } else {
            status::FAILED
        }
    })
}
