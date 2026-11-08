//! The `luna.ui` module: UI nodes are entities with POD components, one per capability.
//!
//! The tree is the World's hierarchy over UI nodes (`tree`); despawning a node despawns its
//! subtree.
//!
//! - **layout** (`PostUpdate`): measures and arranges the nodes a change touched and writes
//!   `UiMeasure`, `UiRect` and `UiGlobal`, then appends the layout events.
//! - **flush_events** (end of `PostUpdate`): appends the frame's coalesced events.
//! - **draw** (`PostUpdate`, after layout, while a renderer runs): paints changed nodes into
//!   primitives and publishes them in the renderer's `RenderUi`.
//!
//! Disabling the module keeps every entity, component and the `UiNames` table; enabling it
//! rebuilds its caches, lays everything out and uploads everything again.

mod caps;
mod components;
pub mod draw;
pub mod events;
mod kinds;
pub mod layout;
mod names;
pub mod style;
pub mod testing;
pub mod text;
pub mod tree;

use std::any::{Any, TypeId};
use std::collections::HashMap;

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, QueryState, Stage, World};
use luna_platform_module::Window;

pub use components::*;
pub use events::UiEvent;
pub use kinds::{KINDS, spawn, spawn_root};
pub use layout::arrangers::{
    ALIGN_BEGIN, ALIGN_CENTER, ALIGN_END, UiBox, UiCenter, UiPanelBox, add_spacer,
};
pub use layout::place::{
    LayoutPreset, PresetMode, place, set_anchor, set_anchors_and_offsets_preset,
    set_anchors_preset, set_grow_direction_preset, set_offsets_preset, set_position, set_rect,
    set_size, set_size_flags, set_stretch_ratio,
};
pub use layout::{PreOrder, UiLayoutStats, layout_now};
pub use names::UiNames;

/// Name of the UI module.
pub const UI: &str = "luna.ui";

pub struct UiModule;

/// Registers the UI components and creates `UiNames`, the settings entity and a screen root
/// when they are missing. `luna.ui` does this at load; call it to use the tree and layout
/// functions on a World without the module.
pub fn init(world: &mut World) {
    world.register::<UiNode>();
    world.register::<UiPart>();
    world.register::<UiRoot>();
    world.register::<UiPlace>();
    world.register::<UiTransform>();
    world.register::<UiOffsetTransform>();
    world.register::<UiCanvas>();
    world.register::<UiModulate>();
    world.register::<UiMouse>();
    world.register::<UiFocus>();
    world.register::<UiStyle>();
    world.register::<UiKind>();
    world.register::<UiA11y>();
    world.register::<UiMeasure>();
    world.register::<UiRect>();
    world.register::<UiGlobal>();
    world.register::<UiState>();
    world.register::<UiSettings>();
    world.register::<UiBox>();
    world.register::<UiCenter>();
    world.register::<UiPanelBox>();
    events::init(world);
    draw::register(world);
    style::register(world);
    text::register(world);
    layout::set_measure(
        world,
        "label",
        layout::MeasureFn {
            min: text::measure_label,
            height_for_width: true,
        },
    );
    if world.resource::<UiNames>().is_none() {
        world.insert_resource(UiNames::default());
    }
    if screen_root(world).is_none() {
        kinds::spawn_root(world, ROOT_SCREEN, [0.0; 2]);
    }
    if settings_entity(world).is_none() {
        let locale = names(world).intern("en");
        let e = world.singleton(style::SETTINGS);
        world.insert(e, (UiSettings::new(locale),));
    }
    if style::default_theme(world).is_none() {
        let s = all::<UiSettings>(world)[0].1;
        style::default_theme::build(world, s.theme_scale, s.default_font);
    }
}

impl Module for UiModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(UI, env!("CARGO_PKG_VERSION"))
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        init(ctx.world());
        let cache = layout::Cache::new(ctx.world());
        ctx.world().insert_resource(cache);
        ctx.add_system(Stage::PreUpdate, "luna.ui.screen", screen_from_window);
        ctx.add_system(Stage::PostUpdate, "luna.ui.layout", layout::layout_now);
        ctx.add_system(Stage::PostUpdate, "luna.ui.flush_events", events::flush);
        let mut draw = draw::Draw::new(ctx.world());
        ctx.add_system(Stage::PostUpdate, "luna.ui.draw", move |w| draw.run(w));
        caps::register(ctx)
    }

    fn unload(&mut self, world: &mut World) {
        world.remove_resource::<luna_renderer::RenderUi>();
        world.remove_resource::<draw::UiDrawStats>();
        world.remove_resource::<text::UiText>();
    }
}

impl UiSettings {
    /// Godot's defaults with the given interned locale.
    pub fn new(locale: u32) -> Self {
        UiSettings {
            project_theme: None,
            default_font: None,
            tooltip_offset: [10.0, 10.0],
            tooltip_delay: 0.5,
            drag_threshold: 10.0,
            theme_scale: 1.0,
            locale,
            snap_controls_to_pixels: true,
            show_focus_on_pointer: 1,
            root_layout_direction: DIR_LOCALE,
            emulate_mouse_from_touch: true,
            emulate_touch_from_mouse: false,
        }
    }
}

/// The `UiNames` resource; created on first use.
pub fn names(world: &mut World) -> &mut UiNames {
    if world.resource::<UiNames>().is_none() {
        world.insert_resource(UiNames::default());
    }
    world.resource_mut::<UiNames>().unwrap()
}

/// The queries of [`all`], kept from call to call by component type.
#[derive(Default)]
struct AllQueries(HashMap<TypeId, Box<dyn Any + Send + Sync>>);

/// Every entity with a `T` and its value.
pub(crate) fn all<T: Component>(world: &mut World) -> Vec<(Entity, T)> {
    let mut kept = world.remove_resource::<AllQueries>().unwrap_or_default();
    let q = kept
        .0
        .entry(TypeId::of::<T>())
        .or_insert_with(|| Box::new(world.query::<(Entity, &'static T)>()))
        .downcast_mut::<QueryState<(Entity, &'static T)>>()
        .unwrap();
    let mut out = Vec::new();
    q.for_each(world, |(e, v)| out.push((e, *v)));
    world.insert_resource(kept);
    out
}

/// The entity holding `UiSettings`.
pub fn settings_entity(world: &mut World) -> Option<Entity> {
    all::<UiSettings>(world).first().map(|(e, _)| *e)
}

/// The first screen root.
pub fn screen_root(world: &mut World) -> Option<Entity> {
    let roots = all::<UiRoot>(world);
    roots
        .into_iter()
        .find(|(_, r)| r.kind == ROOT_SCREEN)
        .map(|(e, _)| e)
}

/// Sizes the screen roots from the `Window` singleton of `luna.platform`; headless (no window)
/// they keep the size last set.
fn screen_from_window(world: &mut World) {
    let platform = luna_platform_module::PLATFORM;
    let window = world
        .find_singleton(platform)
        .and_then(|e| world.get::<Window>(e));
    if let Some(&Window {
        width,
        height,
        scale,
    }) = window
    {
        set_screen_size(world, [width, height], scale);
    }
}

/// Sets the logical size and scale of every screen root.
pub fn set_screen_size(world: &mut World, size: [f32; 2], scale: f32) {
    for (e, r) in all::<UiRoot>(world) {
        if r.kind == ROOT_SCREEN && (r.size != size || r.scale != scale) {
            *world.get_mut::<UiRoot>(e).unwrap() = UiRoot { size, scale, ..r };
        }
    }
}
