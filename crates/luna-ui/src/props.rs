//! Writing UI component fields given as JSON by component short name, as C's `luna_ui_spawn`
//! takes them.

use luna_app::reflect;
use luna_ecs::{Component, ComponentId, Entity, World};
use serde_json::Value;

use crate::*;

/// Components that may be written by short name, and whether they are inputs. Outputs are
/// written by luna.ui only.
fn component_ids(world: &mut World) -> Vec<(&'static str, ComponentId, bool)> {
    fn c<T: Component>(w: &mut World, writable: bool) -> (&'static str, ComponentId, bool) {
        (
            T::NAME.rsplit("::").next().unwrap(),
            w.register::<T>(),
            writable,
        )
    }
    vec![
        c::<UiNode>(world, true),
        c::<UiPart>(world, true),
        c::<UiRoot>(world, true),
        c::<UiPlace>(world, true),
        c::<UiTransform>(world, true),
        c::<UiOffsetTransform>(world, true),
        c::<UiCanvas>(world, true),
        c::<UiModulate>(world, true),
        c::<UiMouse>(world, true),
        c::<UiFocus>(world, true),
        c::<UiStyle>(world, true),
        c::<UiKind>(world, true),
        c::<UiA11y>(world, true),
        c::<UiMeasure>(world, false),
        c::<UiRect>(world, false),
        c::<UiGlobal>(world, false),
        c::<UiState>(world, false),
    ]
}

/// Inserts the defaults of an optional component the node lacks.
fn insert_default(world: &mut World, e: Entity, name: &str) {
    match name {
        "UiTransform" => world.insert(e, (UiTransform::default(),)),
        "UiOffsetTransform" => world.insert(e, (UiOffsetTransform::default(),)),
        "UiModulate" => world.insert(e, (UiModulate::default(),)),
        "UiA11y" => world.insert(e, (UiA11y::default(),)),
        _ => false,
    };
}

/// Writes `props`, field values per component short name (`{"UiPlace": {"offsets": [0, 0,
/// 100, 30]}}`), into node `e`; fields not named keep their values. `UiTransform`,
/// `UiOffsetTransform`, `UiModulate` and `UiA11y` are added with defaults when missing; outputs
/// (`UiRect`, `UiGlobal`, `UiMeasure`, `UiState`) are refused.
pub fn set_props(world: &mut World, e: Entity, props: &Value) -> Result<(), String> {
    let Some(props) = props.as_object() else {
        return Err("props must map component names to field objects".into());
    };
    let known = component_ids(world);
    for (name, fields) in props {
        let short = name.rsplit("::").next().unwrap();
        let Some(&(_, id, writable)) = known.iter().find(|c| c.0 == short) else {
            let names: Vec<_> = known.iter().filter(|c| c.2).map(|c| c.0).collect();
            return Err(format!(
                "no UI component `{name}` (writable: {})",
                names.join(", ")
            ));
        };
        if !writable {
            return Err(format!("`{short}` is written by luna.ui"));
        }
        if !world.has(e, id) {
            insert_default(world, e, short);
        }
        let desc = world.component_desc(id).unwrap().clone();
        let p = world
            .get_raw_mut(e, id)
            .ok_or_else(|| format!("node {} has no `{short}`", e.to_bits()))?;
        // SAFETY: the entity has the component and its column holds `size` bytes per row; the
        // World stays borrowed mutably while the bytes are written.
        let bytes = unsafe { std::slice::from_raw_parts_mut(p, desc.size as usize) };
        reflect::write(world, &desc, fields, bytes).map_err(|e| e.0)?;
    }
    Ok(())
}
