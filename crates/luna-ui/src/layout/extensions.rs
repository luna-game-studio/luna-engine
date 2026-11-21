//! Runtime measures and arrangers.

use std::collections::HashMap;
use std::sync::Mutex;

use luna_ecs::{Entity, EntitySet, Registry, Symbol, component};

use super::MeasureFn;
use super::arrangers::{Kid, Me};
use crate::UiRect;

component! {
    /// Selects an arranger registered under this symbol. Zero leaves the built-in arrangement.
    #[derive(Default)]
    pub struct UiArranger { pub arranger: u32 }
}

/// One child handed to a registered arranger, with its entity and layout inputs.
#[derive(Clone, Copy, Debug)]
pub struct ArrangerChild {
    pub entity: Entity,
    pub kid: Kid,
}

/// A registered arranger's content sizes and child slots. The children are visible and
/// non-top-level, including parts, in tree order. Return one slot per child in that order.
/// Layout fits each child into its slot using its placement. The callbacks may run in parallel.
#[derive(Clone, Copy)]
pub struct ArrangerFn {
    pub measure: fn(&Registry, Entity, [f32; 2], &[ArrangerChild]) -> ([f32; 2], [f32; 2]),
    pub slots: fn(&Registry, Entity, [f32; 2], &Me, &[ArrangerChild]) -> Vec<UiRect>,
}

#[derive(Default)]
pub(crate) struct Extensions {
    measures: HashMap<u32, MeasureFn>,
    arrangers: HashMap<u32, ArrangerFn>,
    changed: bool,
    invalidated: EntitySet,
}

pub(crate) static EXTENSIONS: luna_app::ModuleCache<Mutex<Extensions>> =
    luna_app::ModuleCache::new();

fn with<T>(registry: &Registry, f: impl FnOnce(&mut Extensions) -> T) -> Option<T> {
    let extensions = EXTENSIONS.get(registry)?;
    let mut extensions = extensions.lock().unwrap();
    Some(f(&mut extensions))
}

fn known(registry: &Registry, name: u32) -> bool {
    name != 0 && registry.symbol_name(Symbol(name)).is_some()
}

/// Registers or replaces the measure for a widget kind. Returns false without a live UI module
/// or a valid kind symbol. A linked module removes its functions in its unload hook.
pub fn register_measure(registry: &Registry, kind: u32, f: MeasureFn) -> bool {
    known(registry, kind)
        && with(registry, |x| {
            x.measures.insert(kind, f);
            x.changed = true;
        })
        .is_some()
}

/// Removes a linked measure. The next layout uses the built-in measure again.
pub fn unregister_measure(registry: &Registry, kind: u32) -> bool {
    with(registry, |x| {
        let removed = x.measures.remove(&kind).is_some();
        x.changed |= removed;
        removed
    })
    .unwrap_or_default()
}

/// Registers or replaces an arranger for nodes selecting its symbol with [`UiArranger`].
/// Returns false without a live UI module or a valid arranger symbol.
pub fn register_arranger(registry: &Registry, name: u32, f: ArrangerFn) -> bool {
    known(registry, name)
        && with(registry, |x| {
            x.arrangers.insert(name, f);
            x.changed = true;
        })
        .is_some()
}

/// Removes a linked arranger, allowing its nodes to use ordinary placement or a built-in arranger.
pub fn unregister_arranger(registry: &Registry, name: u32) -> bool {
    with(registry, |x| {
        let removed = x.arrangers.remove(&name).is_some();
        x.changed |= removed;
        removed
    })
    .unwrap_or_default()
}

/// Schedules another measure and arrangement of a node whose custom layout inputs changed.
/// A caller that changes a property read by the parent arranger invalidates the parent too.
pub fn invalidate(registry: &Registry, node: Entity) -> bool {
    registry.contains(node)
        && with(registry, |x| {
            x.invalidated.insert(node);
        })
        .is_some()
}

pub(crate) fn measure(registry: &Registry, kind: u32) -> Option<MeasureFn> {
    with(registry, |x| x.measures.get(&kind).copied()).flatten()
}

pub(crate) fn arranger(registry: &Registry, name: u32) -> Option<ArrangerFn> {
    with(registry, |x| x.arrangers.get(&name).copied()).flatten()
}

pub(crate) fn take_changes(registry: &Registry) -> (bool, EntitySet) {
    with(registry, |x| {
        (
            std::mem::take(&mut x.changed),
            std::mem::take(&mut x.invalidated),
        )
    })
    .unwrap_or_default()
}
