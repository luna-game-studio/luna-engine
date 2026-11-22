//! The `luna.ui_kit` module, built from the same basic UI nodes and events games can use.

#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

mod api;
mod dialog;
mod foldable;
mod menu_buttons;
mod spin;
mod split;
mod tabs;

pub use api::*;
pub use dialog::*;
pub use foldable::*;
pub use menu_buttons::*;
pub use spin::*;
pub use split::*;
pub use tabs::*;

use std::sync::{Arc, Mutex};

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, QueryState, Registry, Stage, SystemDesc};
use luna_ui::{UiCanvas, UiEvent, UiPart, define_kind as define, events};

pub const UI_KIT: &str = "luna.ui_kit";

/// The optional UI widget kit.
pub struct UiKitModule;

#[cfg(feature = "module")]
impl Module for UiKitModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(UI_KIT, env!("CARGO_PKG_VERSION"))
            .requires(luna_ui::UI, "*")
            .provides_api(kit_api::NAME, 0)
            .docs_dir("crates/luna-ui-kit/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-ui-kit/docs")
    }

    fn strings(&self) -> Vec<luna_app::StringsFile> {
        luna_i18n::strings!("crates/luna-ui-kit": "strings/en.strings", "strings/zh-CN.strings")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        api::provide(ctx)?;
        let registry = ctx.registry();
        let english = include_str!(concat!(env!("OUT_DIR"), "/strings/en.strings.json"));
        if !luna_ui::text::register_english_fallback(registry, english) {
            return Err(ModuleError::Failed(
                "registering the English string table".into(),
            ));
        }
        dialog::register(registry);
        foldable::register(registry);
        menu_buttons::register(registry);
        spin::register(registry);
        if !split::register(registry) {
            return Err(ModuleError::Failed("registering the split arranger".into()));
        }
        let split_inputs = Arc::new(Mutex::new(split::SplitInputs::default()));
        let split_update = Arc::clone(&split_inputs);
        if !tabs::register(registry) {
            return Err(ModuleError::Failed(
                "registering the tab container arranger".into(),
            ));
        }
        events::register_kinds(
            registry,
            &[
                DIALOG_CANCELED,
                DIALOG_CONFIRMED,
                DIALOG_CUSTOM_ACTION,
                FOLDED,
                GROUP_EXPANDED,
                MENU_ABOUT_TO_POPUP,
                MENU_ITEM_PRESSED,
                OPTION_ITEM_FOCUSED,
                OPTION_ITEM_SELECTED,
                SPIN_VALUE_CHANGED,
                SPLIT_DRAG_ENDED,
                SPLIT_DRAG_STARTED,
                SPLIT_DRAGGED,
                TAB_CHANGED,
                TAB_CLICKED,
                TAB_CLOSE_PRESSED,
                TAB_CONTAINER_CHANGED,
                TAB_CONTAINER_CLICKED,
                TAB_CONTAINER_SELECTED,
                TAB_HOVERED,
                TAB_SELECTED,
            ],
        );
        let tab_positions = tabs::SELECTED_POSITIONS.own(registry, Some(Default::default()));
        let mut spin_inputs = spin::SpinInputs::default();
        let mut cursor = events::cursor(registry);
        ctx.add_system(Stage::Update, "luna.ui_kit.update", move |registry| {
            let mut split_inputs = split_update.lock().unwrap();
            let received = events::read(registry, &mut cursor).unwrap_or_default();
            for (event, payload) in received {
                let Some(source) = event.source else { continue };
                dialog::window(registry, source, event);
                if let Some(UiPart {
                    owner: Some(owner),
                    part: name,
                }) = registry.get::<UiPart>(source).copied()
                {
                    dialog::input(registry, source, owner, name, event, &payload);
                    foldable::input(registry, source, owner, name, event);
                    menu_buttons::input(registry, source, owner, name, event);
                    spin_inputs.input(registry, source, owner, name, event, &payload);
                    split_inputs.input(registry, source, owner, event, &payload);
                    tabs::input(registry, source, owner, name, event, &payload);
                }
            }
            dialog::sync(registry);
            foldable::sync(registry);
            menu_buttons::sync(registry);
            spin_inputs.sync(registry);
            split_inputs.sync(registry);
            tabs::sync(registry, &tab_positions);
        });
        let mut split_paint = split::SplitPaint::default();
        ctx.system(
            SystemDesc {
                exclusive: true,
                after: vec![luna_ui::LAYOUT.into()],
                before: vec![luna_ui::DRAW.into()],
                ..SystemDesc::new("luna.ui_kit.paint_splits", Stage::PostUpdate)
            },
            move |registry, _: &mut QueryState<()>| {
                split_paint.run(registry, &split_inputs.lock().unwrap())
            },
        )?;
        Ok(())
    }

    fn unload(&mut self, registry: &mut Registry) {
        split::unload(registry);
        tabs::unload(registry);
    }
}

fn instances<T: Component>(registry: &mut Registry) -> Vec<(Entity, T)> {
    let mut query = registry.query::<(Entity, &T)>().with::<luna_ui::UiNode>();
    let mut nodes = Vec::new();
    query.for_each(registry, |(node, state)| nodes.push((node, *state)));
    nodes
}

fn mark_part(registry: &mut Registry, owner: Entity, child: Entity, name: &str) {
    let part = registry.intern(name).0;
    registry.insert(
        child,
        (UiPart {
            owner: Some(owner),
            part,
        },),
    );
}

fn spawn_part(
    registry: &mut Registry,
    owner: Entity,
    parent: Entity,
    name: &str,
    kind: &str,
) -> Result<Entity, String> {
    let child = luna_ui::spawn(registry, kind, Some(parent))?;
    mark_part(registry, owner, child, name);
    Ok(child)
}

/// Gets a named part of a kit widget, including parts inside other parts.
pub fn part(registry: &Registry, owner: Entity, name: &str) -> Option<Entity> {
    let name = registry.symbol(name)?.0;
    let mut pending: Vec<_> = registry.children(owner).collect();
    while let Some(node) = pending.pop() {
        if registry
            .get::<UiPart>(node)
            .is_some_and(|part| part.owner == Some(owner) && part.part == name)
        {
            return Some(node);
        }
        if registry
            .get::<UiPart>(node)
            .is_some_and(|part| part.owner == Some(owner))
        {
            pending.extend(registry.children(node));
        }
    }
    None
}

fn set_visible(registry: &mut Registry, node: Entity, visible: bool) {
    if registry
        .get::<UiCanvas>(node)
        .is_some_and(|canvas| canvas.visible != visible)
    {
        registry.get_mut::<UiCanvas>(node).unwrap().visible = visible;
    }
}

fn signal(
    registry: &mut Registry,
    name: &str,
    node: Entity,
    cause: u32,
    item: Option<Entity>,
    i: [i64; 2],
) {
    let mut event = events::event(registry, name, cause, node);
    event.item = item;
    event.i = i;
    events::emit(registry, event, &[]);
}

// A UI input log carries the platform record as its payload.
fn input_record(
    registry: &Registry,
    event: UiEvent,
    payload: &[u8],
) -> Option<luna_platform_module::InputEvent> {
    (registry.symbol("input")?.0 == event.kind
        && payload.len() == std::mem::size_of::<luna_platform_module::InputEvent>())
    .then(|| luna_platform_module::InputEvent::from_bytes(payload))
}

fn now(registry: &Registry) -> f64 {
    registry
        .find_singleton(luna_ecs::CORE)
        .and_then(|core| registry.get::<luna_ecs::Time>(core))
        .map_or(0.0, |time| time.elapsed)
}

fn role(registry: &mut Registry, node: Entity, name: &str) {
    let role = registry.intern(name).0;
    registry.insert(
        node,
        (luna_ui::UiA11y {
            role,
            ..luna_ui::UiA11y::default()
        },),
    );
}
