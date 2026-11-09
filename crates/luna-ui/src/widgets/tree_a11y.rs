//! Trees for a screen reader: the tree node holds its shown rows as nested tree items (an
//! item's node id is its entity's, as a UI node's is), the cursor row is the reader's focus,
//! and a reader's actions on a row fold, select and activate it.

use luna_ecs::{Entity, World};
use luna_platform::accesskit::{Action, Node, Role, Toggled};

use super::tree::*;
use crate::a11y::node_id;

/// The rows shown under `e` (a tree's top rows for the tree, an item's children while it is
/// expanded).
fn rows_under(world: &World, e: Entity) -> Vec<Entity> {
    let kids = if let Ok(c) = tree_config(world, e) {
        match tree_root(world, e) {
            Some(r) if c.hide_root && row(world, r).visible => item_children(world, r),
            Some(r) => vec![r],
            None => vec![],
        }
    } else if row(world, e).collapsed {
        vec![]
    } else {
        item_children(world, e)
    };
    kids.into_iter()
        .filter(|&k| row(world, k).visible)
        .collect()
}

/// Describes tree `e`: its role, selection mode, scroll actions and rows.
pub(crate) fn describe_tree(world: &World, e: Entity, n: &mut Node) -> bool {
    let Ok(c) = tree_config(world, e) else {
        return false;
    };
    n.set_role(Role::Tree);
    if c.select_mode == TREE_SELECT_MULTI {
        n.set_multiselectable();
    }
    for a in [
        Action::ScrollUp,
        Action::ScrollDown,
        Action::ScrollLeft,
        Action::ScrollRight,
    ] {
        n.add_action(a);
    }
    n.set_children(
        rows_under(world, e)
            .into_iter()
            .map(node_id)
            .collect::<Vec<_>>(),
    );
    true
}

/// Describes tree item `e`: its shown cell texts as its name, its folding, selection and first
/// check cell, its actions and shown child rows. Rows have no bounds of their own.
pub(crate) fn describe_item(world: &World, e: Entity, n: &mut Node) -> bool {
    let Some(r) = world.get::<UiTreeItem>(e).copied() else {
        return false;
    };
    n.set_role(Role::TreeItem);
    n.clear_bounds();
    let cells = item_cells(world, e);
    let texts = item_texts(world, e);
    let shown: Vec<String> = cells
        .iter()
        .zip(&texts)
        .map(|(c, t)| shown_text(c, t))
        .filter(|s| !s.is_empty())
        .collect();
    if !shown.is_empty() {
        n.set_label(shown.join(", "));
    }
    n.set_selected(cells.iter().any(|c| c.selectable && c.selected));
    if let Some(c) = cells.iter().find(|c| c.mode == CELL_MODE_CHECK) {
        n.set_toggled(match (c.indeterminate, c.checked) {
            (true, _) => Toggled::Mixed,
            (false, true) => Toggled::True,
            (false, false) => Toggled::False,
        });
    }
    if !item_children(world, e).is_empty() {
        n.set_expanded(!r.collapsed);
        n.add_action(if r.collapsed {
            Action::Expand
        } else {
            Action::Collapse
        });
    }
    for a in [Action::Click, Action::Focus, Action::Blur] {
        n.add_action(a);
    }
    n.set_children(
        rows_under(world, e)
            .into_iter()
            .map(node_id)
            .collect::<Vec<_>>(),
    );
    true
}

/// The row a reader's focus goes to while tree `e` holds the keyboard focus: its cursor.
pub(crate) fn focused_row(world: &World, e: Entity) -> Option<Entity> {
    tree_config(world, e).ok()?;
    tree_cursor(world, e).map(|c| c.0)
}

/// A reader's `action` on tree item `e`: `click` selects it and activates it, `focus` selects
/// it, `blur` deselects it, `expand` and `collapse` fold it, `scroll_into_view` scrolls to it.
pub(crate) fn act(world: &mut World, e: Entity, action: &str, cause: u32) {
    let Some(t) = item_tree(world, e) else {
        return;
    };
    let col = tree_cursor(world, t)
        .filter(|c| c.0 == e)
        .map_or(0, |c| c.1.max(0));
    match action {
        "click" | "focus" => {
            if let Ok(c) = tree_config(world, t) {
                select_cell_as(world, t, &c, e, col as usize, true, cause);
            }
            if action == "click" {
                emit(
                    world,
                    t,
                    "item_activated",
                    cause,
                    Some(e),
                    [col as i64, 0],
                    [0.0; 2],
                );
            }
        }
        "blur" => {
            let _ = deselect_cell(world, e, col);
        }
        "expand" | "collapse" => {
            let _ = collapse(world, e, action == "collapse", cause);
        }
        "scroll_into_view" => {
            let _ = scroll_to_item(world, e, false);
        }
        _ => {}
    }
}
