//! Runtime measures and arrangers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use luna_ecs::{Entity, EntitySet, Registry, component};

use super::MeasureFn;
use super::arrangers::{Kid, Me};
use super::providers::{self, Definitions, UiArrangerDef, UiMeasureDef, known};
use crate::UiRect;

component! {
    /// Selects an arranger registered under this symbol. Zero leaves the built-in arrangement.
    #[derive(Default)]
    pub struct UiArranger { #[symbol] pub arranger: u32 }
}

/// One child handed to a registered arranger, with its entity and layout inputs.
#[derive(Clone, Copy, Debug)]
pub struct ArrangerChild {
    pub entity: Entity,
    pub kid: Kid,
}

/// Computes a registered arranger's content minimum and desired sizes.
pub type ArrangerMeasureFn =
    fn(&Registry, Entity, [f32; 2], &[ArrangerChild]) -> ([f32; 2], [f32; 2]);

/// Gives each arranged child a slot in the parent.
pub type ArrangerSlotsFn = fn(&Registry, Entity, [f32; 2], &Me, &[ArrangerChild]) -> Vec<UiRect>;

/// A registered arranger's content sizes and child slots. The children are visible and
/// non-top-level, including parts, in tree order. Return one slot per child in that order.
/// Layout fits each child into its slot using its placement. The callbacks may run in parallel.
#[derive(Clone, Copy)]
pub struct ArrangerFn {
    pub measure: ArrangerMeasureFn,
    pub slots: ArrangerSlotsFn,
}

#[derive(Clone, Default)]
pub(super) struct Measures {
    linked: HashMap<u32, MeasureFn>,
    provided: HashMap<u32, UiMeasureDef>,
}

#[derive(Default)]
pub(crate) struct Extensions {
    measures: Arc<Measures>,
    arrangers: HashMap<u32, ArrangerFn>,
    provided_arrangers: HashMap<u32, UiArrangerDef>,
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

/// Registers or replaces the measure for a widget kind. Returns false without a live UI module
/// or a valid kind symbol. A linked module removes its functions in its unload hook.
pub fn register_measure(registry: &Registry, kind: u32, f: MeasureFn) -> bool {
    known(registry, kind)
        && with(registry, |x| {
            Arc::make_mut(&mut x.measures).linked.insert(kind, f);
            x.changed = true;
        })
        .is_some()
}

/// Removes a linked measure. The next layout uses the built-in measure again.
pub fn unregister_measure(registry: &Registry, kind: u32) -> bool {
    with(registry, |x| {
        let removed = Arc::make_mut(&mut x.measures)
            .linked
            .remove(&kind)
            .is_some();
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

/// Layout takes one shared snapshot for the whole pass.
pub(super) fn measures(registry: &Registry) -> Option<Arc<Measures>> {
    with(registry, |x| Arc::clone(&x.measures))
}

impl Measures {
    pub fn measure(
        &self,
        registry: &Registry,
        kind: u32,
        node: Entity,
        width: f32,
    ) -> Option<([f32; 2], bool)> {
        if let Some(f) = self.linked.get(&kind) {
            let min = (f.min)(registry, node, width);
            return super::valid_size(min).then_some((min, f.height_for_width));
        }
        let def = *self.provided.get(&kind)?;
        providers::measure(registry, def, node, width).map(|min| (min, def.height_for_width))
    }
}

pub(super) fn update_providers(registry: &Registry, definitions: Definitions, reloaded: bool) {
    with(registry, |x| {
        if x.measures.provided != definitions.measures {
            Arc::make_mut(&mut x.measures).provided = definitions.measures;
            x.changed = true;
        }
        if x.provided_arrangers != definitions.arrangers {
            x.provided_arrangers = definitions.arrangers;
            x.changed = true;
        }
        x.changed |=
            reloaded && (!x.measures.provided.is_empty() || !x.provided_arrangers.is_empty());
    });
}

pub(super) enum RegisteredArranger {
    Linked(ArrangerFn),
    Provider(UiArrangerDef),
}

impl RegisteredArranger {
    pub fn measure(
        &self,
        registry: &Registry,
        node: Entity,
        size: [f32; 2],
        kids: Vec<ArrangerChild>,
    ) -> Option<([f32; 2], [f32; 2])> {
        match self {
            Self::Linked(f) => Some((f.measure)(registry, node, size, &kids)),
            Self::Provider(def) => providers::arrange_measure(registry, *def, node, size, kids)
                .map(|m| (m.min, m.desired)),
        }
    }

    pub fn slots(
        &self,
        registry: &Registry,
        node: Entity,
        size: [f32; 2],
        me: &Me,
        kids: Vec<ArrangerChild>,
    ) -> Option<Vec<UiRect>> {
        match self {
            Self::Linked(f) => Some((f.slots)(registry, node, size, me, &kids)),
            Self::Provider(def) => providers::arrange_slots(registry, *def, node, size, me, kids),
        }
    }
}

pub(super) fn arranger(registry: &Registry, name: u32) -> Option<RegisteredArranger> {
    with(registry, |x| {
        x.arrangers
            .get(&name)
            .copied()
            .map(RegisteredArranger::Linked)
            .or_else(|| {
                x.provided_arrangers
                    .get(&name)
                    .copied()
                    .map(RegisteredArranger::Provider)
            })
    })
    .flatten()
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
