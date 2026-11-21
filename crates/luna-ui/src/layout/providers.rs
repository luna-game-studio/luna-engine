//! The reflected definitions and ABI records for layout functions provided by modules.

use std::cell::RefCell;
use std::collections::HashMap;

use luna_abi::status;
use luna_app::{
    Api, ApiCall, ModuleContext, ModuleError, provided_api, provided_api_revision, reflect,
};
use luna_ecs::{
    ChangeFeed, ChangeLogKey, Component, Disabled, Entity, Poll, Prefab, Registry, Symbol,
    component,
};

use super::{ArrangerChild, arrangers::Me};
use crate::{UiRect, api::Empty};

component! {
    /// A widget kind's runtime measure, provided by a chunk entry of the named API table.
    #[derive(Default)]
    pub struct UiMeasureDef {
        pub kind: u32,
        pub api: u32,
        pub entry: u32,
        pub height_for_width: bool,
    }
}

component! {
    /// Layout's measure request for a node at its current width.
    #[derive(Default)]
    pub struct MeasureInput { pub node: Option<Entity>, pub width: f32 }
}

component! {
    /// The measure provider's content minimum.
    #[derive(Default)]
    pub struct MeasureOutput { pub min: [f32; 2] }
}

#[derive(Default, PartialEq)]
pub(super) struct Definitions {
    pub measures: HashMap<u32, UiMeasureDef>,
    pub arrangers: HashMap<u32, UiArrangerDef>,
}

impl Definitions {
    pub fn is_empty(&self) -> bool {
        self.measures.is_empty() && self.arrangers.is_empty()
    }
}

/// At most one usable definition per symbol. These definitions name providers without keeping
/// their code alive after the App unloads them.
#[derive(Default)]
pub(super) struct Providers {
    changes: ChangeFeed,
    revision: u64,
    has_definitions: bool,
}

impl Providers {
    pub fn refresh(&mut self, registry: &mut Registry) {
        let revision = provided_api_revision(registry);
        let changed = self.changes.poll(registry, |w| {
            vec![
                ChangeLogKey::Component(w.register::<UiMeasureDef>()),
                ChangeLogKey::Component(w.register::<UiArrangerDef>()),
                ChangeLogKey::Component(w.register::<Disabled>()),
                ChangeLogKey::Component(w.register::<Prefab>()),
            ]
        });
        let reloaded = revision != self.revision;
        self.revision = revision;
        if changed == Poll::Nothing && !(self.has_definitions && reloaded) {
            return;
        }
        let mut measures = crate::all::<UiMeasureDef>(registry);
        let mut arrangers = crate::all::<UiArrangerDef>(registry);
        self.has_definitions = !measures.is_empty() || !arrangers.is_empty();
        measures.sort_unstable_by_key(|(e, _)| e.to_bits());
        arrangers.sort_unstable_by_key(|(e, _)| e.to_bits());
        let mut defs = Definitions::default();
        for (_, def) in measures {
            if known(registry, def.kind)
                && let Some(api) = provider(registry, def.api)
                && supports::<MeasureInput, MeasureOutput>(&api, def.entry)
            {
                defs.measures.entry(def.kind).or_insert(def);
            }
        }
        for (_, def) in arrangers {
            if known(registry, def.arranger)
                && let Some(api) = provider(registry, def.api)
                && supports::<ArrangeInput, ArrangeMeasure>(&api, def.measure)
                && supports::<ArrangeInput, UiRect>(&api, def.slot)
            {
                defs.arrangers.entry(def.arranger).or_insert(def);
            }
        }
        super::extensions::update_providers(registry, defs, reloaded);
    }
}

pub(super) fn known(registry: &Registry, name: u32) -> bool {
    name != 0 && registry.symbol_name(Symbol(name)).is_some()
}

fn provider(registry: &Registry, name: u32) -> Option<Api> {
    if name == 0 {
        return None;
    }
    provided_api(registry, registry.symbol_name(Symbol(name))?)
}

fn supports<I: Component, O: Component>(api: &Api, entry: u32) -> bool {
    let f = &api.description()["functions"][entry as usize];
    matches!(f["thread"].as_str(), Some("chunk" | "any"))
        && same_record::<I>(&f["input"])
        && same_record::<O>(&f["output"])
}

fn same_record<T: Component>(v: &serde_json::Value) -> bool {
    let Ok(actual) = reflect::parse_descriptor(v) else {
        return false;
    };
    let expect = T::descriptor();
    actual.size == expect.size
        && actual.align == expect.align
        && actual.fields.len() == expect.fields.len()
        && expect.fields.iter().all(|e| {
            actual.fields.iter().any(|a| {
                e.name == a.name && e.offset == a.offset && e.kind == a.kind && e.count == a.count
            })
        })
}

pub(super) fn measure(
    registry: &Registry,
    def: UiMeasureDef,
    node: Entity,
    width: f32,
) -> Option<[f32; 2]> {
    let api = provider(registry, def.api)?;
    let input = MeasureInput {
        node: Some(node),
        width,
    };
    let out: MeasureOutput = api.call(def.entry, registry.into(), &input).ok()?;
    super::valid_size(out.min).then_some(out.min)
}

component! {
    /// A symbol's arranger, provided by two chunk entries of the named API table.
    #[derive(Default)]
    pub struct UiArrangerDef {
        pub arranger: u32,
        pub api: u32,
        pub measure: u32,
        pub slot: u32,
    }
}

component! {
    /// The node's layout inputs and the current child index for the slot entry.
    #[derive(Default)]
    pub struct ArrangeInput {
        pub node: Option<Entity>,
        pub size: [f32; 2],
        pub max: [f32; 2],
        pub count: u32,
        pub index: u32,
        pub rtl: bool,
        pub propagate_max: bool,
    }
}

component! {
    /// The arranger provider's content minimum and desired size.
    #[derive(Default)]
    pub struct ArrangeMeasure { pub min: [f32; 2], pub desired: [f32; 2] }
}

component! {
    /// Looks up a child of the arranger callback currently on this thread.
    #[derive(Default)]
    pub struct LayoutChild { pub node: Option<Entity>, pub index: u32 }
}

component! {
    /// The child's entity, measure and placement in a registered arranger's pass.
    #[derive(Default)]
    pub struct LayoutChildData {
        pub child: Option<Entity>,
        pub min: [f32; 2],
        pub desired: [f32; 2],
        pub max: [f32; 2],
        pub anchors: [f32; 4],
        pub offsets: [f32; 4],
        pub custom_min: [f32; 2],
        pub custom_max: [f32; 2],
        pub stretch_ratio: f32,
        pub grow: [u8; 2],
        pub size_flags: [u8; 2],
        pub propagate_max: bool,
        pub layout_dir: u8,
    }
}

component! {
    /// The node whose custom layout inputs changed.
    #[derive(Default)]
    pub struct LayoutInvalidate { pub node: Option<Entity> }
}

luna_app::api! {
    /// Calls available to runtime layout providers and the systems that update their inputs.
    pub mod ui_layout_api = "luna.ui.layout.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND)]
            fn child(LayoutChild) -> LayoutChildData;
        1 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND)]
            fn invalidate(LayoutInvalidate) -> Empty;
    }
}

pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide(ui_layout_api::table(), |call: &mut ApiCall| {
        let w = call.registry.read();
        if call.entry == 0 {
            let Ok(arg) = call.input::<LayoutChild>() else {
                return status::INVALID;
            };
            let Some(child) = child(w, arg) else {
                return status::NOT_FOUND;
            };
            call.output(&child)
        } else {
            let Ok(arg) = call.input::<LayoutInvalidate>() else {
                return status::INVALID;
            };
            if arg.node.is_some_and(|e| super::invalidate(w, e)) {
                call.output(&Empty {})
            } else {
                status::NOT_FOUND
            }
        }
    })
}

struct Children {
    registry: u64,
    node: Entity,
    kids: Vec<ArrangerChild>,
}

thread_local! {
    // The ABI has fixed-size records. Each callback can read any of these children through
    // the layout API while its input snapshot is on the calling thread.
    static CHILDREN: RefCell<Option<Children>> = const { RefCell::new(None) };
}

fn with_children<T>(
    registry: &Registry,
    node: Entity,
    kids: Vec<ArrangerChild>,
    f: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Children>);

    impl Drop for Restore {
        fn drop(&mut self) {
            CHILDREN.with(|p| p.replace(self.0.take()));
        }
    }

    let scope = Children {
        registry: registry.id(),
        node,
        kids,
    };
    let _restore = Restore(CHILDREN.with(|p| p.replace(Some(scope))));
    f()
}

fn child(registry: &Registry, arg: LayoutChild) -> Option<LayoutChildData> {
    CHILDREN.with(|p| {
        let children = p.borrow();
        let scope = children.as_ref()?;
        if scope.registry != registry.id() || Some(scope.node) != arg.node {
            return None;
        }
        let child = scope.kids.get(arg.index as usize)?;
        let (m, p) = (child.kid.measure, child.kid.place);
        Some(LayoutChildData {
            child: Some(child.entity),
            min: m.min,
            desired: m.desired,
            max: m.max,
            anchors: p.anchors,
            offsets: p.offsets,
            custom_min: p.min_size,
            custom_max: p.max_size,
            stretch_ratio: p.stretch_ratio,
            grow: p.grow,
            size_flags: p.size_flags,
            propagate_max: p.propagate_max,
            layout_dir: p.layout_dir,
        })
    })
}

pub(super) fn arrange_measure(
    registry: &Registry,
    def: UiArrangerDef,
    node: Entity,
    size: [f32; 2],
    kids: Vec<ArrangerChild>,
) -> Option<ArrangeMeasure> {
    let api = provider(registry, def.api)?;
    let me = super::me_of(registry, node);
    let input = arrange_input(node, size, &me, kids.len());
    with_children(registry, node, kids, || {
        api.call(def.measure, registry.into(), &input).ok()
    })
}

pub(super) fn arrange_slots(
    registry: &Registry,
    def: UiArrangerDef,
    node: Entity,
    size: [f32; 2],
    me: &Me,
    kids: Vec<ArrangerChild>,
) -> Option<Vec<UiRect>> {
    let api = provider(registry, def.api)?;
    let mut input = arrange_input(node, size, me, kids.len());
    with_children(registry, node, kids, || {
        (0..input.count)
            .map(|index| {
                input.index = index;
                api.call(def.slot, registry.into(), &input).ok()
            })
            .collect()
    })
}

fn arrange_input(node: Entity, size: [f32; 2], me: &Me, count: usize) -> ArrangeInput {
    ArrangeInput {
        node: Some(node),
        size,
        max: me.max,
        count: count as u32,
        index: 0,
        rtl: me.rtl,
        propagate_max: me.propagate_max,
    }
}
