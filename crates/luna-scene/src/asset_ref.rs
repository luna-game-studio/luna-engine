//! Asset references: the record an entity-typed field keeps when it names an Asset or one of its
//! Asset Parts, its wire form in a scene's blob, and the row walks that read, write and remap
//! those fields.

use std::collections::HashMap;

use luna_ecs::{ComponentDesc, ComponentId, EcsError, Entity, Registry, ScalarKind, Symbol};

use crate::AssetId;
use crate::scene::Name;

/// Blob of a Scene or Prefab entity: what its entity-typed fields name as an Asset or Asset
/// Part, as records of the component and field names, the array element, the id, the asset's
/// path (a hint for files) and the part path. Loading points the fields at those entities and
/// drops the blob.
pub const ASSET_REFS_BLOB: &str = "luna-scene::asset_refs";

/// One record of [`ASSET_REFS_BLOB`].
#[derive(Clone)]
pub(crate) struct AssetRef {
    pub component: String,
    pub field: String,
    pub element: u32,
    pub id: u64,
    /// Where the asset's file is, as far as known; empty when unknown.
    pub path: String,
    /// `Name`s from the asset down to the entity, joined by `/`; empty for the asset itself.
    pub part: String,
}

impl AssetRef {
    /// `id` or `id:part`.
    pub fn text(&self) -> String {
        let id = AssetId { id: self.id }.to_string();
        match self.part.as_str() {
            "" => id,
            part => format!("{id}:{part}"),
        }
    }
}

/// Records as bytes (little-endian): a count, then per record the component and field names,
/// the element (u32), the id (u64), the path and the part, each text a u32 length and UTF-8.
pub(crate) fn write_refs(refs: &[AssetRef]) -> Vec<u8> {
    let mut o = Vec::new();
    let text = |o: &mut Vec<u8>, s: &str| {
        o.extend_from_slice(&(s.len() as u32).to_le_bytes());
        o.extend_from_slice(s.as_bytes());
    };
    o.extend_from_slice(&(refs.len() as u32).to_le_bytes());
    for r in refs {
        text(&mut o, &r.component);
        text(&mut o, &r.field);
        o.extend_from_slice(&r.element.to_le_bytes());
        o.extend_from_slice(&r.id.to_le_bytes());
        text(&mut o, &r.path);
        text(&mut o, &r.part);
    }
    o
}

pub(crate) fn read_refs(mut b: &[u8]) -> Option<Vec<AssetRef>> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, rest) = b.split_at_checked(n)?;
        *b = rest;
        Some(a)
    }
    let u32_ = |b: &mut &[u8]| Some(u32::from_le_bytes(take(b, 4)?.try_into().ok()?));
    let text = |b: &mut &[u8]| {
        let n = u32_(b)? as usize;
        String::from_utf8(take(b, n)?.to_vec()).ok()
    };
    let refs: Option<Vec<AssetRef>> = (0..u32_(&mut b)?)
        .map(|_| {
            Some(AssetRef {
                component: text(&mut b)?,
                field: text(&mut b)?,
                element: u32_(&mut b)?,
                id: u64::from_le_bytes(take(&mut b, 8)?.try_into().ok()?),
                path: text(&mut b)?,
                part: text(&mut b)?,
            })
        })
        .collect();
    refs.filter(|_| b.is_empty())
}

/// One entity-typed slot of a component's row: the field it belongs to, its array element, where
/// it sits in the row and what it names.
pub(crate) struct Slot<'a> {
    pub field: &'a str,
    pub element: u32,
    pub offset: usize,
    pub target: Option<Entity>,
}

/// The entity-typed slots of `component`'s row on `e`; empty when the entity lacks that
/// component.
pub(crate) fn slots_of(registry: &Registry, e: Entity, id: ComponentId) -> Vec<Slot<'_>> {
    let Some(desc) = registry.component_desc(id) else {
        return Vec::new();
    };
    let Some(ptr) = registry.get_raw(e, id) else {
        return Vec::new();
    };
    // SAFETY: the row holds the `size` bytes `desc` describes.
    let row = unsafe { std::slice::from_raw_parts(ptr, desc.size as usize) };
    slots(desc, row)
}

/// The entity-typed slots of a row of `desc`, as `bytes` holds it.
pub(crate) fn slots<'a>(desc: &'a ComponentDesc, bytes: &[u8]) -> Vec<Slot<'a>> {
    let mut out = Vec::new();
    for f in desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
        for k in 0..f.count {
            let offset = (f.offset + 8 * k) as usize;
            let target = std::array::from_fn::<u8, 8, _>(|i| bytes[offset + i]);
            out.push(Slot {
                field: f.name.as_str(),
                element: k,
                offset,
                target: Entity::from_bits(u64::from_ne_bytes(target)),
            });
        }
    }
    out
}

/// The components of `registry` that hold at least one entity-typed field.
fn with_entity_fields(registry: &Registry) -> Vec<(ComponentId, ComponentDesc)> {
    registry
        .components()
        .filter(|(_, d)| d.fields.iter().any(|f| f.kind == ScalarKind::Entity))
        .map(|(id, d)| (id, d.clone()))
        .collect()
}

/// Points every entity-typed slot of `entities` at what `map` returns for it, leaving the slots
/// it does not name as they are.
pub(crate) fn remap(registry: &mut Registry, entities: &[Entity], map: &HashMap<Entity, Entity>) {
    let ids = with_entity_fields(registry);
    for (id, desc) in ids {
        for &e in entities {
            let Some(ptr) = registry.get_raw_mut(e, id) else {
                continue;
            };
            // SAFETY: the row holds the `size` bytes `desc` describes.
            let row = unsafe { std::slice::from_raw_parts_mut(ptr, desc.size as usize) };
            for slot in slots(&desc, row) {
                let Some(to) = slot.target.and_then(|t| map.get(&t)) else {
                    continue;
                };
                row[slot.offset..slot.offset + 8].copy_from_slice(&to.to_bits().to_ne_bytes());
            }
        }
    }
}

/// Fills the entity-typed slots `to` left empty with what the same slot of `from` holds.
pub(crate) fn keep_empty(registry: &mut Registry, from: Entity, to: Entity) {
    let ids = with_entity_fields(registry);
    for (id, desc) in ids {
        let Some(p) = registry.get_raw(from, id) else {
            continue;
        };
        // SAFETY: the row holds the `size` bytes `desc` describes.
        let original = unsafe { std::slice::from_raw_parts(p, desc.size as usize) }.to_vec();
        let Some(p) = registry.get_raw_mut(to, id) else {
            continue;
        };
        // SAFETY: as above, in the copy's row.
        let row = unsafe { std::slice::from_raw_parts_mut(p, desc.size as usize) };
        for slot in slots(&desc, row) {
            if slot.target.is_some() {
                continue;
            }
            let at = slot.offset;
            if original[at..at + 8] != [0; 8] {
                row[at..at + 8].copy_from_slice(&original[at..at + 8]);
            }
        }
    }
}

/// Writes the slot `component.field[element]` of `e`; `None` empties it.
pub(crate) fn set(
    registry: &mut Registry,
    e: Entity,
    component: &str,
    field: &str,
    element: u32,
    target: Option<Entity>,
) -> Result<(), EcsError> {
    let bad = EcsError::InvalidSnapshot;
    let (id, at) = registry
        .component_id_by_name(component)
        .and_then(|id| Some((id, registry.component_desc(id)?)))
        .and_then(|(id, d)| {
            let f = d.fields.iter().find(|f| f.name == field)?;
            (f.kind == ScalarKind::Entity && element < f.count)
                .then_some((id, (f.offset + 8 * element) as usize))
        })
        .ok_or_else(|| bad(format!("`{component}.{field}` is no entity field")))?;
    let p = registry.get_raw_mut(e, id).ok_or_else(|| {
        bad(format!(
            "asset references into `{component}`, which the entity lacks"
        ))
    })?;
    let bits = target.map_or(0, |t| t.to_bits());
    // SAFETY: the row holds the field's 8 bytes at `at`.
    unsafe {
        p.add(at)
            .cast::<[u8; 8]>()
            .write_unaligned(bits.to_ne_bytes());
    }
    Ok(())
}

/// The asset (an entity with an [`AssetId`]) `e` is or is a part of, and the [`Name`] path from
/// the asset to `e`.
pub(crate) fn asset_of(registry: &Registry, mut e: Entity) -> Option<(Entity, String)> {
    let mut path = Vec::new();
    loop {
        if registry.get::<AssetId>(e).is_some() {
            path.reverse();
            return Some((e, path.join("/")));
        }
        path.push(name_of(registry, e)?);
        e = registry.parent(e)?;
    }
}

/// The entity below `asset` whose [`Name`] path from it is `part` (`/`-joined; empty for `asset`
/// itself); the first child with a name wins.
pub(crate) fn part_of(registry: &Registry, asset: Entity, part: &str) -> Option<Entity> {
    part.split('/')
        .filter(|s| !s.is_empty())
        .try_fold(asset, |at, name| {
            registry
                .children(at)
                .find(|&c| name_of(registry, c) == Some(name))
        })
}

/// The `Name` of `e`.
pub(crate) fn name_of(registry: &Registry, e: Entity) -> Option<&str> {
    registry.symbol_name(Symbol(registry.get::<Name>(e)?.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_ecs::{Component, component};

    component! {
        pub struct Link {
            pub target: Option<Entity>,
            pub many: [Option<Entity>; 2],
            pub weight: f32,
        }
    }
    component! { pub struct Other { pub target: Option<Entity> } }

    fn named(registry: &mut Registry, name: &str) -> Entity {
        let name = registry.intern(name).0;
        registry.spawn((Name { name },))
    }

    fn linked(registry: &mut Registry, target: Option<Entity>) -> Entity {
        registry.spawn((Link {
            target,
            many: [None, None],
            weight: 1.0,
        },))
    }

    #[test]
    fn a_remap_points_every_entity_field_of_the_named_entities_only() {
        let mut registry = Registry::new();
        let (a, b) = (registry.spawn_empty(), registry.spawn_empty());
        let first = linked(&mut registry, Some(a));
        let other = linked(&mut registry, Some(a));
        let map: HashMap<Entity, Entity> = [(a, b)].into_iter().collect();

        remap(&mut registry, &[first], &map);

        assert_eq!(registry.get::<Link>(first).unwrap().target, Some(b));
        assert_eq!(
            registry.get::<Link>(other).unwrap().target,
            Some(a),
            "an entity the call did not name keeps its slot"
        );
    }

    #[test]
    fn a_remap_points_arrays_and_leaves_fields_of_other_kinds_alone() {
        let mut registry = Registry::new();
        let (a, b) = (registry.spawn_empty(), registry.spawn_empty());
        let e = registry.spawn((Link {
            target: Some(a),
            many: [Some(a), None],
            weight: 2.0,
        },));
        let map: HashMap<Entity, Entity> = [(a, b)].into_iter().collect();

        remap(&mut registry, &[e], &map);

        let l = registry.get::<Link>(e).unwrap();
        assert_eq!(l.target, Some(b));
        assert_eq!(l.many, [Some(b), None]);
        assert_eq!(l.weight, 2.0, "a field that is no entity is untouched");
    }

    #[test]
    fn keeping_empty_slots_takes_only_what_the_copy_left_empty() {
        let mut registry = Registry::new();
        let source = registry.spawn_empty();
        let kept = registry.spawn_empty();
        let from = linked(&mut registry, Some(source));
        let to = linked(&mut registry, Some(kept));

        keep_empty(&mut registry, from, to);

        assert_eq!(
            registry.get::<Link>(to).unwrap().target,
            Some(kept),
            "a slot the copy filled stays"
        );

        let empty = linked(&mut registry, None);
        keep_empty(&mut registry, from, empty);
        assert_eq!(registry.get::<Link>(empty).unwrap().target, Some(source));
        assert_eq!(
            registry.get::<Link>(from).unwrap().target,
            Some(source),
            "the source keeps its own"
        );
    }

    #[test]
    fn setting_and_clearing_a_slot_names_the_component_field_and_element() {
        let mut registry = Registry::new();
        let e = linked(&mut registry, None);
        let target = registry.spawn_empty();

        set(
            &mut registry,
            e,
            <Link as Component>::NAME,
            "many",
            0,
            Some(target),
        )
        .unwrap();
        assert_eq!(registry.get::<Link>(e).unwrap().many[0], Some(target));

        set(
            &mut registry,
            e,
            <Link as Component>::NAME,
            "many",
            1,
            Some(target),
        )
        .unwrap();
        assert_eq!(registry.get::<Link>(e).unwrap().many[1], Some(target));

        set(
            &mut registry,
            e,
            <Link as Component>::NAME,
            "target",
            0,
            Some(target),
        )
        .unwrap();
        assert_eq!(registry.get::<Link>(e).unwrap().target, Some(target));

        set(
            &mut registry,
            e,
            <Link as Component>::NAME,
            "target",
            0,
            None,
        )
        .unwrap();
        assert_eq!(registry.get::<Link>(e).unwrap().target, None, "cleared");
        assert_eq!(
            registry.get::<Link>(e).unwrap().many[0],
            Some(target),
            "only the named slot"
        );
    }

    #[test]
    fn a_slot_that_is_no_entity_field_or_no_field_at_all_is_refused() {
        let mut registry = Registry::new();
        let e = linked(&mut registry, None);
        assert!(
            set(
                &mut registry,
                e,
                <Link as Component>::NAME,
                "weight",
                0,
                None
            )
            .is_err()
        );
        assert!(
            set(
                &mut registry,
                e,
                <Link as Component>::NAME,
                "missing",
                0,
                None
            )
            .is_err()
        );
        assert!(set(&mut registry, e, "NoSuchComponent", "target", 0, None).is_err());
        assert!(
            set(
                &mut registry,
                e,
                <Link as Component>::NAME,
                "target",
                1,
                None
            )
            .is_err(),
            "a non-array field has one element"
        );
    }

    #[test]
    fn the_slots_of_a_row_are_its_entity_fields_in_field_and_element_order() {
        let mut registry = Registry::new();
        let a = registry.spawn_empty();
        let e = registry.spawn((Link {
            target: Some(a),
            many: [None, Some(a)],
            weight: 0.0,
        },));
        let id = registry.register::<Link>();

        let slots = slots_of(&registry, e, id);
        let named: Vec<(&str, u32, Option<Entity>)> = slots
            .iter()
            .map(|s| (s.field, s.element, s.target))
            .collect();
        assert_eq!(
            named,
            vec![
                ("target", 0, Some(a)),
                ("many", 0, None),
                ("many", 1, Some(a)),
            ]
        );
        let other = registry.register::<Other>();
        assert!(
            slots_of(&registry, e, other).is_empty(),
            "a component it lacks"
        );
    }

    #[test]
    fn a_record_reads_back_from_its_wire_form() {
        let refs = vec![
            AssetRef {
                component: "MeshInstance".into(),
                field: "mesh".into(),
                element: 0,
                id: 42,
                path: "models/ship.glb".into(),
                part: "materials/hull".into(),
            },
            AssetRef {
                component: "Link".into(),
                field: "many".into(),
                element: 1,
                id: 7,
                path: String::new(),
                part: String::new(),
            },
        ];
        let back = read_refs(&write_refs(&refs)).expect("the bytes it wrote");
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].component, "MeshInstance");
        assert_eq!(back[0].element, 0);
        assert_eq!(back[0].id, 42);
        assert_eq!(back[0].part, "materials/hull");
        assert_eq!(back[1].field, "many");
        assert_eq!(back[1].element, 1);
        assert_eq!(
            back[0].text(),
            format!("{}:materials/hull", AssetId { id: 42 })
        );
        assert!(
            read_refs(&write_refs(&refs)[..8]).is_none(),
            "a cut record is refused"
        );
    }

    #[test]
    fn an_asset_path_and_its_part_are_found_in_both_directions() {
        let mut registry = Registry::new();
        let asset = named(&mut registry, "ship");
        registry.insert(asset, (AssetId { id: 1 },));
        let part = named(&mut registry, "hull");
        let deeper = named(&mut registry, "paint");
        registry.attach(part, asset, None).unwrap();
        registry.attach(deeper, part, None).unwrap();

        assert_eq!(
            asset_of(&registry, deeper),
            Some((asset, "hull/paint".into()))
        );
        assert_eq!(asset_of(&registry, asset), Some((asset, String::new())));
        assert_eq!(part_of(&registry, asset, "hull/paint"), Some(deeper));
        assert_eq!(part_of(&registry, asset, ""), Some(asset));
        assert_eq!(part_of(&registry, asset, "hull/none"), None);
    }
}
