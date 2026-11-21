//! Reflected accessibility roles, state and actions.

use std::collections::HashMap;

use luna_ecs::{ChangeFeed, ChangeLogKey, Disabled, Poll, Prefab, Registry, Symbol};
use luna_platform::accesskit::{Action, Node, Role, Toggled};

use crate::UiA11yRole;

use super::roles;

/// The flags of `UiA11y::state`.
pub const STATE_CHECKED: u32 = 1 << 0;
pub const STATE_UNCHECKED: u32 = 1 << 1;
pub const STATE_MIXED: u32 = 1 << 2;
pub const STATE_SELECTED: u32 = 1 << 3;
pub const STATE_UNSELECTED: u32 = 1 << 4;
pub const STATE_EXPANDED: u32 = 1 << 5;
pub const STATE_COLLAPSED: u32 = 1 << 6;
pub const STATE_DISABLED: u32 = 1 << 7;
pub const STATE_READ_ONLY: u32 = 1 << 8;
pub const STATE_REQUIRED: u32 = 1 << 9;
pub const STATE_MULTISELECTABLE: u32 = 1 << 10;

macro_rules! actions {
    ($($bit:ident = $index:literal => $action:ident),+ $(,)?) => {
        $(pub const $bit: u32 = 1 << $index;)+
        const ACTIONS: &[(u32, Action)] = &[$(($bit, Action::$action)),+];
    };
}

actions! {
    ACTION_CLICK = 0 => Click,
    ACTION_FOCUS = 1 => Focus,
    ACTION_BLUR = 2 => Blur,
    ACTION_COLLAPSE = 3 => Collapse,
    ACTION_EXPAND = 4 => Expand,
    ACTION_DECREMENT = 5 => Decrement,
    ACTION_INCREMENT = 6 => Increment,
    ACTION_HIDE_TOOLTIP = 7 => HideTooltip,
    ACTION_SHOW_TOOLTIP = 8 => ShowTooltip,
    ACTION_REPLACE_SELECTED_TEXT = 9 => ReplaceSelectedText,
    ACTION_SCROLL_DOWN = 10 => ScrollDown,
    ACTION_SCROLL_LEFT = 11 => ScrollLeft,
    ACTION_SCROLL_RIGHT = 12 => ScrollRight,
    ACTION_SCROLL_UP = 13 => ScrollUp,
    ACTION_SCROLL_INTO_VIEW = 14 => ScrollIntoView,
    ACTION_SCROLL_TO_POINT = 15 => ScrollToPoint,
    ACTION_SET_SCROLL_OFFSET = 16 => SetScrollOffset,
    ACTION_SET_TEXT_SELECTION = 17 => SetTextSelection,
    ACTION_SET_SEQUENTIAL_FOCUS_NAVIGATION_STARTING_POINT = 18 => SetSequentialFocusNavigationStartingPoint,
    ACTION_SET_VALUE = 19 => SetValue,
    ACTION_SHOW_CONTEXT_MENU = 20 => ShowContextMenu,
}

pub(super) fn apply_state(node: &mut Node, state: u32) {
    let has = |flag| state & flag != 0;
    if has(STATE_MIXED) {
        node.set_toggled(Toggled::Mixed);
    } else if has(STATE_CHECKED) {
        node.set_toggled(Toggled::True);
    } else if has(STATE_UNCHECKED) {
        node.set_toggled(Toggled::False);
    }
    if has(STATE_SELECTED | STATE_UNSELECTED) {
        node.set_selected(has(STATE_SELECTED));
    }
    if has(STATE_EXPANDED | STATE_COLLAPSED) {
        node.set_expanded(has(STATE_EXPANDED));
    }
    if has(STATE_DISABLED) {
        node.set_disabled();
    }
    if has(STATE_READ_ONLY) {
        node.set_read_only();
    }
    if has(STATE_REQUIRED) {
        node.set_required();
    }
    if has(STATE_MULTISELECTABLE) {
        node.set_multiselectable();
    }
}

pub(super) fn apply_actions(node: &mut Node, actions: u32) {
    for &(bit, action) in ACTIONS {
        if actions & bit != 0 {
            node.add_action(action);
        }
    }
}

#[derive(Default)]
pub(crate) struct RoleTable {
    changes: ChangeFeed,
    roles: HashMap<u32, Role>,
    revision: u64,
}

pub(crate) static ROLE_TABLE: luna_app::Slot<RoleTable> = luna_app::Slot::new();

pub(super) fn refresh(registry: &mut Registry) {
    let Some(mut table) = ROLE_TABLE.take(registry) else {
        return;
    };
    if table.changes.poll(registry, |w| {
        vec![
            ChangeLogKey::Component(w.register::<UiA11yRole>()),
            ChangeLogKey::Component(w.register::<Disabled>()),
            ChangeLogKey::Component(w.register::<Prefab>()),
        ]
    }) != Poll::Nothing
    {
        let mut defs = crate::all::<UiA11yRole>(registry);
        defs.sort_unstable_by_key(|(e, _)| e.to_bits());
        let mut roles = HashMap::new();
        for (_, def) in defs {
            if def.name != 0
                && registry.symbol_name(Symbol(def.name)).is_some()
                && let Some(role) = registry
                    .symbol_name(Symbol(def.role))
                    .and_then(roles::role_named)
            {
                roles.entry(def.name).or_insert(role);
            }
        }
        if roles != table.roles {
            table.roles = roles;
            table.revision = table.revision.wrapping_add(1);
        }
    }
    ROLE_TABLE.put(registry, table);
}

pub(super) fn revision(registry: &Registry) -> u64 {
    ROLE_TABLE.read(registry).map_or(0, |r| r.revision)
}

pub(super) fn role(registry: &Registry, symbol: u32) -> Option<Role> {
    if symbol == 0 {
        return None;
    }
    let name = registry.symbol_name(Symbol(symbol))?;
    roles::role_named(name).or_else(|| ROLE_TABLE.read(registry)?.roles.get(&symbol).copied())
}
