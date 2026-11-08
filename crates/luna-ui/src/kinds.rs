//! Widget kinds: a kind name maps to the bundle a new node of that kind gets.

use luna_ecs::{Entity, World};

use crate::*;

/// Kinds `spawn` knows.
pub const KINDS: &[&str] = &["control", "box", "hbox", "vbox", "center", "label"];

/// Spawns a node of `kind` with Godot's defaults, attached last under `parent`.
pub fn spawn(world: &mut World, kind: &str, parent: Option<Entity>) -> Result<Entity, String> {
    if !KINDS.contains(&kind) {
        return Err(format!(
            "unknown UI kind `{kind}` (kinds: {})",
            KINDS.join(", ")
        ));
    }
    if let Some(p) = parent {
        tree::node(world, p)?;
    }
    let e = world.spawn_empty();
    insert_kind(world, e, kind)?;
    if let Some(p) = parent {
        world.attach(e, p, None).map_err(|err| err.to_string())?;
    }
    Ok(e)
}

/// Gives `e` the bundle of `kind`, keeping its flags if it already is a node.
pub(crate) fn insert_kind(world: &mut World, e: Entity, kind: &str) -> Result<(), String> {
    if !KINDS.contains(&kind) {
        return Err(format!(
            "unknown UI kind `{kind}` (kinds: {})",
            KINDS.join(", ")
        ));
    }
    let node = world.get::<UiNode>(e).copied().unwrap_or_default();
    let name = kind;
    let kind = UiKind {
        kind: names(world).intern(kind),
    };
    let base = (
        node,
        UiPlace::default(),
        UiCanvas::default(),
        UiMouse::default(),
        UiFocus::default(),
        UiStyle::default(),
        kind,
    );
    let outputs = (
        UiMeasure::default(),
        UiRect::default(),
        UiGlobal::default(),
        UiState { flags: 0 },
    );
    if !world.insert(e, base) {
        return Err(format!("entity {} does not exist", e.to_bits()));
    }
    world.insert(e, outputs);
    let container = match name {
        "box" | "hbox" => world.insert(e, (UiBox::default(),)),
        "vbox" => world.insert(
            e,
            (UiBox {
                vertical: true,
                ..UiBox::default()
            },),
        ),
        "center" => world.insert(e, (UiCenter::default(),)),
        "label" => {
            // Godot's label ignores the mouse and shrinks to its text in containers.
            world.insert(e, (text::UiLabel::default(),));
            world.get_mut::<UiMouse>(e).unwrap().filter = MOUSE_IGNORE;
            world.get_mut::<UiPlace>(e).unwrap().size_flags = [SIZE_FILL, SIZE_SHRINK_CENTER];
            false
        }
        _ => false,
    };
    if container {
        world.get_mut::<UiMouse>(e).unwrap().filter = MOUSE_PASS;
        world.get_mut::<UiPlace>(e).unwrap().propagate_max = true;
    }
    Ok(())
}

/// Spawns a root of `kind` (`ROOT_*`) with a logical `size`.
pub fn spawn_root(world: &mut World, kind: u8, size: [f32; 2]) -> Entity {
    let e = world.spawn_empty();
    insert_kind(world, e, "control").unwrap();
    world.insert(
        e,
        (UiRoot {
            kind,
            size,
            ..UiRoot::default()
        },),
    );
    e
}
