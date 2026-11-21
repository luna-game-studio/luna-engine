//! The `luna.ui_kit` module, built from the same basic UI nodes and events games can use.

mod foldable;

pub use foldable::*;

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, Registry, Stage};
use luna_ui::{UiCanvas, UiKindDef, UiPart, UiStyle, events};

pub const UI_KIT: &str = "luna.ui_kit";

/// The optional UI widget kit.
pub struct UiKitModule;

impl Module for UiKitModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(UI_KIT, env!("CARGO_PKG_VERSION")).requires(luna_ui::UI, "*")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        foldable::register(registry);
        let mut cursor = events::cursor(registry);
        ctx.add_system(Stage::Update, "luna.ui_kit.update", move |registry| {
            let received = events::read(registry, &mut cursor).unwrap_or_default();
            for (event, _) in received {
                let Some(source) = event.source else { continue };
                if let Some(UiPart {
                    owner: Some(owner),
                    part: name,
                }) = registry.get::<UiPart>(source).copied()
                {
                    foldable::input(registry, source, owner, name, event);
                }
            }
            foldable::sync(registry);
        });
        Ok(())
    }
}

fn define(registry: &mut Registry, name: &str, theme_type: &str) -> Option<Entity> {
    let name = registry.intern(name).0;
    let type_name = registry.intern(theme_type).0;
    // Definitions remain across module unloads so existing nodes and prefabs keep their kinds.
    let mut definitions = registry.query::<&UiKindDef>();
    let mut exists = false;
    definitions.for_each(registry, |definition| exists |= definition.name == name);
    (!exists).then(|| {
        registry.spawn((
            UiKindDef { name },
            UiStyle {
                type_name,
                ..UiStyle::default()
            },
        ))
    })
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
    let mut pending = luna_ui::tree::children(registry, owner);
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
            pending.extend(luna_ui::tree::children(registry, node));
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
