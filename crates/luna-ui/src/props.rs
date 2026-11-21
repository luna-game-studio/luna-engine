//! Writing UI component fields given as JSON by component short name, as C's `luna_ui_spawn`
//! takes them.

use luna_app::reflect;
use luna_ecs::{Component, ComponentId, Entity, Registry};
use serde_json::Value;

use crate::*;

/// Components that may be written by short name, and whether they are inputs. Outputs are
/// written by luna.ui only.
fn component_ids(registry: &mut Registry) -> Vec<(&'static str, ComponentId, bool)> {
    fn c<T: Component>(w: &mut Registry, writable: bool) -> (&'static str, ComponentId, bool) {
        (
            T::NAME.rsplit("::").next().unwrap(),
            w.register::<T>(),
            writable,
        )
    }
    vec![
        c::<UiNode>(registry, true),
        c::<UiPart>(registry, true),
        c::<UiRoot>(registry, true),
        c::<UiPlace>(registry, true),
        c::<UiTransform>(registry, true),
        c::<UiOffsetTransform>(registry, true),
        c::<UiCanvas>(registry, true),
        c::<UiModulate>(registry, true),
        c::<UiMouse>(registry, true),
        c::<UiFocus>(registry, true),
        c::<UiStyle>(registry, true),
        c::<UiKind>(registry, true),
        c::<UiA11y>(registry, true),
        c::<UiArranger>(registry, true),
        c::<UiMeasure>(registry, false),
        c::<UiRect>(registry, false),
        c::<UiGlobal>(registry, false),
        c::<UiState>(registry, false),
    ]
}

/// Inserts the defaults of an optional component the node lacks.
fn insert_default(registry: &mut Registry, e: Entity, name: &str) {
    match name {
        "UiTransform" => registry.insert(e, (UiTransform::default(),)),
        "UiOffsetTransform" => registry.insert(e, (UiOffsetTransform::default(),)),
        "UiModulate" => registry.insert(e, (UiModulate::default(),)),
        "UiA11y" => registry.insert(e, (UiA11y::default(),)),
        "UiArranger" => registry.insert(e, (UiArranger::default(),)),
        _ => false,
    };
}

/// Writes `props`, field values per component short name (`{"UiPlace": {"offsets": [0, 0,
/// 100, 30]}}`), into node `e`; fields not named keep their values. `UiTransform`,
/// `UiOffsetTransform`, `UiModulate`, `UiA11y` and `UiArranger` are added with defaults when
/// missing. The UI module owns `UiRect`, `UiGlobal`, `UiMeasure` and `UiState`.
pub fn set_props(registry: &mut Registry, e: Entity, props: &Value) -> Result<(), String> {
    let Some(props) = props.as_object() else {
        return Err("props must map component names to field objects".into());
    };
    let known = component_ids(registry);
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
        if !registry.has(e, id) {
            insert_default(registry, e, short);
        }
        let desc = registry.component_desc(id).unwrap().clone();
        let p = registry
            .get_raw_mut(e, id)
            .ok_or_else(|| format!("node {} has no `{short}`", e.to_bits()))?;
        // SAFETY: the entity has the component and its column holds `size` bytes per row; the
        // Registry stays borrowed mutably while the bytes are written.
        let bytes = unsafe { std::slice::from_raw_parts_mut(p, desc.size as usize) };
        reflect::write(registry, &desc, fields, bytes).map_err(|e| e.0)?;
    }
    Ok(())
}
