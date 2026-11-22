//! The `luna.ui` module: UI nodes are entities with POD components, one per capability.
//!
//! The tree is the Registry's hierarchy over UI nodes (`tree`); despawning a node despawns its
//! subtree.
//!
//! - **windows** (`PreUpdate`): shows and hides window roots (`overlay`).
//! - **native** (`PreUpdate`): native windows the OS resized take the new size (`overlay`).
//! - **route** (`PreUpdate`): routes the frame's pointer input to nodes (`input`).
//! - **requests** (`PostUpdate`): applies draw and event requests sent by systems.
//! - **layout** (`PostUpdate`): measures and arranges the nodes a change touched and writes
//!   `UiMeasure`, `UiRect` and `UiGlobal`, then appends the layout events.
//! - **overlay** (`PostUpdate`, after layout): hides closing popups, places and sizes windows
//!   (laying out again when one changed) and paints their decorations.
//! - **flush_events** (end of `PostUpdate`): appends the frame's coalesced events.
//! - **a11y** (end of `PostUpdate`): sends an attached screen reader the nodes that changed
//!   (`a11y`).
//! - **draw** (`PostUpdate`, after layout, while a renderer runs): paints changed nodes into
//!   primitives and publishes them on the roots as the renderer's `UiDrawList`.
//!
//! Disabling the module keeps every entity, component and symbol; enabling it
//! rebuilds its caches, lays everything out and uploads everything again.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

pub mod a11y;
pub mod api;
mod caps;
mod components;
pub mod draw;
pub mod events;
mod import;
pub mod input;
mod kinds;
pub mod layout;
pub mod overlay;
mod props;
mod requests;
pub mod style;
#[cfg(feature = "testing")]
pub mod testing;
pub mod text;
pub mod tree;
pub mod widgets;

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, QueryState, Registry, Stage, Symbol};
use luna_platform_module::Window;

pub use components::*;
pub use events::UiEvent;
pub use import::{FONT_IMPORTER, FONT_IMPORTER_VERSION, UI_CODEC, UI_IMPORT, UiImportModule};
pub use input::*;
pub use kinds::{UiKindDef, define as define_kind, spawn, spawn_batch, spawn_root};
pub use layout::arrangers::{
    ALIGN_BEGIN, ALIGN_CENTER, ALIGN_END, UiBox, UiCenter, UiPanelBox, add_spacer,
};
pub use layout::arrangers::{
    LAST_WRAP_BEGIN, LAST_WRAP_CENTER, LAST_WRAP_END, LAST_WRAP_INHERIT, UiFlow, flow_lines,
};
pub use layout::arrangers::{
    STRETCH_COVER, STRETCH_FIT, STRETCH_HEIGHT_CONTROLS_WIDTH, STRETCH_WIDTH_CONTROLS_HEIGHT,
    UiAspect, UiGrid, UiMargin,
};
pub use layout::place::{
    LayoutPreset, PresetMode, place, set_anchor, set_anchors_and_offsets_preset,
    set_anchors_preset, set_grow_direction_preset, set_offsets_preset, set_position, set_rect,
    set_size, set_size_flags, set_stretch_ratio,
};
pub use layout::{MeasureFn, PreOrder, UiArranger, UiArrangerDef, UiLayoutStats, UiMeasureDef};
pub use overlay::*;
pub use props::set_props;
pub use requests::{UiDrawRequest, UiEmitRequest};
pub use widgets::line_edit::{
    LineEditDone, LineEditEdit, LineEditMenu, LineEditSelect, UiLineEdit, UiTextEdit, UiTextFields,
    line_edit_api,
};
pub use widgets::rich_text::{
    RICH_APPEND_BLOB, RICH_ASSETS_BLOB, RICH_FX_BLOB, RICH_FX_ENV_BLOB, RICH_MENU_COPY,
    RICH_MENU_SELECT_ALL, RICH_SELECTED_BLOB, RICH_V_SCROLL_PART, RichFxGlyph, RichTextDone,
    RichTextMenu, RichTextNode, RichTextPop, RichTextScrollTo, UiRichDocs, UiRichText,
    UiRichTextState, UiTextEffect, rich_text_api, rich_text_append, rich_text_deselect,
    rich_text_edit, rich_text_is_menu_visible, rich_text_menu_option, rich_text_parsed_text,
    rich_text_read, rich_text_scroll_bar, rich_text_scroll_to_line, rich_text_scroll_to_paragraph,
    rich_text_select_all, rich_text_selected_text,
};
pub use widgets::scroll::{
    FOCUS_PART, H_SCROLL_PART, HINT_BOTTOM_RIGHT_PART, HINT_TOP_LEFT_PART, SCROLL_HINT_MODE_ALL,
    SCROLL_HINT_MODE_BOTTOM_AND_RIGHT, SCROLL_HINT_MODE_DISABLED, SCROLL_HINT_MODE_TOP_AND_LEFT,
    SCROLL_MODE_AUTO, SCROLL_MODE_DISABLED, SCROLL_MODE_MAXIMIZE_FIRST, SCROLL_MODE_RESERVE,
    SCROLL_MODE_SHOW_ALWAYS, SCROLL_MODE_SHOW_NEVER, Scroll, UiScroll, V_SCROLL_PART,
    ensure_control_visible, scroll_api, scroll_bars, scroll_offset, set_scroll,
};
pub use widgets::subviewport::UiSubViewportHost;
pub use widgets::text_edit::{
    CARETS_BLOB, TextEditAction, TextEditAddCaret, TextEditCaretIndex, TextEditClipboard,
    TextEditDone, TextEditRange, TextEditSelect, UiTextArea, UiTextAreas, WORD_SEPARATORS_BLOB,
    text_edit, text_edit_api, text_edit_buffer,
};
pub use widgets::visuals::{
    UiColorRect, UiNinePatch, UiPanel, UiSeparator, UiTextureRect, set_nine_patch_texture,
};

/// Name of the UI module.
pub const UI: &str = "luna.ui";
/// Labels of the systems that lay out and draw the UI; modules that feed them this frame run
/// before them.
pub const REQUESTS: &str = "luna.ui.requests";
pub const LAYOUT: &str = "luna.ui.layout";
pub const DRAW: &str = "luna.ui.draw";

/// The `luna.ui` module. Its cache (layout, resolved styles, the frame's coalesced events) lives
/// in its systems and is rebuilt from the Registry when it loads.
#[derive(Default)]
pub struct UiModule {
    measures: Vec<(String, MeasureFn)>,
    /// Caches reached from the Registry, while the module is loaded.
    caches: Vec<Arc<dyn Any + Send + Sync>>,
}

impl UiModule {
    /// Gives nodes of `kind` the content minimum `f` (instead of their components' own).
    pub fn measure(mut self, kind: &str, f: MeasureFn) -> Self {
        self.measures.push((kind.to_string(), f));
        self
    }
}

/// Registers the UI components and creates the settings and a screen root
/// when they are missing. `luna.ui` does this at load; call it to use the tree and layout
/// functions on a Registry without the module.
pub fn init(registry: &mut Registry) {
    registry.register::<UiNode>();
    registry.register::<UiPart>();
    registry.register::<UiRoot>();
    registry.register::<UiPlace>();
    registry.register::<UiTransform>();
    registry.register::<UiOffsetTransform>();
    registry.register::<UiCanvas>();
    registry.register::<UiModulate>();
    registry.register::<UiMouse>();
    registry.register::<UiFocus>();
    registry.register::<UiStyle>();
    registry.register::<UiKind>();
    registry.register::<UiA11y>();
    registry.register::<UiA11yRole>();
    registry.register::<UiMeasure>();
    registry.register::<UiRect>();
    registry.register::<UiGlobal>();
    registry.register::<UiState>();
    registry.register::<UiSettings>();
    registry.register::<UiArranger>();
    registry.register::<UiArrangerDef>();
    registry.register::<UiMeasureDef>();
    registry.register::<UiBox>();
    registry.register::<UiCenter>();
    registry.register::<UiPanelBox>();
    widgets::visuals::register(registry);
    widgets::subviewport::register(registry);
    widgets::range::register(registry);
    widgets::button::register(registry);
    widgets::line_edit::register(registry);
    widgets::menu::register(registry);
    widgets::scroll::register(registry);
    widgets::rich_text::register(registry);
    widgets::text_edit::register(registry);
    registry.register::<UiMargin>();
    registry.register::<UiAspect>();
    registry.register::<UiGrid>();
    registry.register::<UiFlow>();
    events::channel(registry);
    input::register(registry);
    overlay::register(registry);
    draw::register(registry);
    a11y::register(registry);
    style::register(registry);
    text::register(registry);
    // The screen root is a fresh App's entity 0, ahead of the kind definitions.
    let root = screen_root(registry)
        .is_none()
        .then(|| registry.spawn_empty());
    kinds::init(registry);
    if let Some(e) = root {
        kinds::make_root(registry, e, ROOT_SCREEN, [0.0; 2]);
    }
    if settings_entity(registry).is_none() {
        let e = registry.singleton(UI);
        registry.insert(e, (UiSettings::default(),));
    }
    if style::default_theme(registry).is_none() {
        let s = all::<UiSettings>(registry)[0].1;
        style::default_theme::build(registry, s.theme_scale, s.default_font);
    }
}

#[cfg(feature = "module")]
impl Module for UiModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(UI, env!("CARGO_PKG_VERSION"))
            .provides_api(api::ui_api::NAME, 2)
            .provides_api(layout::ui_layout_api::NAME, 0)
            .provides_api(focus_api::NAME, 0)
            .provides_api(widgets::line_edit::line_edit_api::NAME, 0)
            .provides_api(widgets::menu::menu_api::NAME, 0)
            .provides_api(widgets::scroll::scroll_api::NAME, 0)
            .provides_api(widgets::rich_text::rich_text_api::NAME, 1)
            .provides_api(widgets::text_edit::text_edit_api::NAME, 1)
            .provides_api(window_api::NAME, 0)
            .docs_dir("crates/luna-ui/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-ui/docs")
    }

    fn strings(&self) -> Vec<luna_app::StringsFile> {
        luna_i18n::strings!("crates/luna-ui": "strings/en.strings", "strings/zh-CN.strings")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        self.caches = own_caches(ctx.registry());
        init(ctx.registry());
        self.caches.push(input::own_hits(ctx.registry()));
        let keys = luna_i18n::check_bound_keys(ctx.registry(), UI, text::bound_keys);
        self.caches.push(keys);
        let w = ctx.registry();
        // The assets these blobs name stay loaded while their holders live.
        // A script fallback serves any text of its scripts, and nothing names it.
        let declared = luna_scene::holding_blob(w, text::SCRIPTS_BLOB);
        let lists = [
            (text::FALLBACKS_BLOB, 8, 0),
            (text::FONT_PAGES_BLOB, 8, 0),
            (style::ITEMS_BLOB, 28, 12),
            (style::OVERRIDES_BLOB, 28, 12),
            (RICH_ASSETS_BLOB, 8, 0),
        ];
        for (name, stride, offset) in lists {
            luna_scene::entity_blob(w, name, stride, offset);
        }
        self.caches.push(declared);
        luna_scene::register_kind(w, "theme", style::UiTheme::NAME)
            .map_err(|_| ModuleError::Failed("registering the `theme` kind".into()))?;
        for (kind, f) in &self.measures {
            let kind = w.intern(kind).0;
            layout::register_measure(w, kind, *f);
        }
        let cache = Arc::new(Mutex::new(layout::Cache::new(w)));
        ctx.add_system(Stage::PreUpdate, "luna.ui.screen", screen_from_window);
        ctx.add_system(Stage::PreUpdate, "luna.ui.windows", |w| {
            overlay::sync_windows(w, events::CAUSE_API)
        });
        let mut os_sizes = overlay::OsSizes::new(ctx.registry());
        ctx.add_system(Stage::PreUpdate, "luna.ui.native", move |w| os_sizes.run(w));
        let mut router = input::Router::new(ctx.registry());
        ctx.add_system(Stage::PreUpdate, "luna.ui.route", move |w| router.run(w));
        let mut requests = requests::Requests::new(ctx.registry());
        ctx.system(
            luna_ecs::SystemDesc {
                before: vec![LAYOUT.into()],
                ..labelled(REQUESTS)
            },
            move |w, _: &mut QueryState<()>| requests.run(w),
        )?;
        let c = cache.clone();
        ctx.system(labelled(LAYOUT), move |w, _: &mut QueryState<()>| {
            c.lock().unwrap().frame(w)
        })?;
        let overlay = "luna.ui.overlay";
        let flush_events = "luna.ui.flush_events";
        let accessibility = "luna.ui.a11y";
        let c = cache.clone();
        ctx.system(
            labelled_after(overlay, LAYOUT),
            move |w, _: &mut QueryState<()>| {
                if overlay::after_layout(w) {
                    c.lock().unwrap().frame(w)
                }
            },
        )?;
        ctx.system(
            labelled_after(flush_events, overlay),
            move |w, _: &mut QueryState<()>| {
                widgets::text_edit::flush(w);
                events::flush(w)
            },
        )?;
        let mut a11y = a11y::A11y::new(ctx.registry());
        ctx.system(
            labelled_after(accessibility, flush_events),
            move |w, _: &mut QueryState<()>| a11y.run(w),
        )?;
        let mut draw = draw::Draw::new(ctx.registry());
        ctx.system(
            labelled_after(DRAW, accessibility),
            move |w, _: &mut QueryState<()>| draw.run(w),
        )?;
        api::provide(ctx)?;
        layout::provide_layout_api(ctx)?;
        input::provide_focus_api(ctx)?;
        widgets::line_edit::provide(ctx)?;
        widgets::menu::provide(ctx)?;
        widgets::scroll::provide(ctx)?;
        widgets::rich_text::provide(ctx)?;
        widgets::text_edit::provide(ctx)?;
        overlay::provide(ctx)?;
        caps::register(ctx)
    }

    fn unload(&mut self, registry: &mut Registry) {
        draw::unpublish(registry);
        self.caches.clear();
    }
}

/// An exclusive `PostUpdate` system named and labelled `name`.
fn labelled(name: &str) -> luna_ecs::SystemDesc {
    luna_ecs::SystemDesc {
        exclusive: true,
        labels: vec![name.into()],
        ..luna_ecs::SystemDesc::new(name, Stage::PostUpdate)
    }
}

fn labelled_after(name: &str, after: &str) -> luna_ecs::SystemDesc {
    luna_ecs::SystemDesc {
        after: vec![after.into()],
        ..labelled(name)
    }
}

/// Gives `registry` the module's caches that code holding only the Registry reaches, empty; the
/// module instance keeps them until it unloads.
fn own_caches(registry: &Registry) -> Vec<Arc<dyn Any + Send + Sync>> {
    vec![
        text::TEXT.own(registry, None),
        text::ENGLISH_FALLBACK.own(registry, Some(Default::default())),
        events::PENDING.own(registry, Some(events::Pending::default())),
        events::KINDS.own(
            registry,
            Some(
                events::BUILTIN_KINDS
                    .iter()
                    .map(|&name| name.to_string())
                    .collect(),
            ),
        ),
        layout::LAYOUT_STATS.own(registry, None),
        {
            let extensions = Arc::new(Mutex::new(layout::Extensions::default()));
            layout::EXTENSIONS.set(registry, &extensions);
            extensions
        },
        draw::DRAW_STATS.own(registry, None),
        a11y::DESCRIBED.own(registry, None),
        a11y::ROLE_TABLE.own(registry, Some(Default::default())),
        ALL_QUERIES.own(registry, None),
        widgets::line_edit::FIELDS.own(registry, None),
        kinds::DEFS.own(registry, None),
        widgets::range::FOLLOW.own(registry, None),
        widgets::text_edit::AREAS.own(registry, None),
        widgets::subviewport::HOSTS.own(registry, None),
        {
            let docs = Arc::new(widgets::rich_text::UiRichDocs::default());
            widgets::rich_text::RICH_DOCS.set(registry, &docs);
            docs
        },
    ]
}

/// What the last layout did, while `luna.ui` runs.
pub fn layout_stats(registry: &Registry) -> Option<UiLayoutStats> {
    layout::LAYOUT_STATS.read(registry).map(|s| *s)
}

/// What the draw system did in the last frame, while `luna.ui` runs.
pub fn draw_stats(registry: &Registry) -> Option<draw::UiDrawStats> {
    draw::DRAW_STATS.read(registry).map(|s| *s)
}

/// Godot's defaults.
impl Default for UiSettings {
    fn default() -> Self {
        UiSettings {
            project_theme: None,
            default_font: None,
            tooltip_offset: [10.0, 10.0],
            tooltip_delay: 0.5,
            drag_threshold: 10.0,
            theme_scale: 1.0,
            snap_controls_to_pixels: true,
            show_focus_on_pointer: 1,
            root_layout_direction: DIR_LANGUAGE,
            emulate_mouse_from_touch: true,
            emulate_touch_from_mouse: false,
            embed_subwindows: true,
        }
    }
}

/// The queries of [`all`], kept from call to call by component type.
pub(crate) static ALL_QUERIES: luna_app::Slot<AllQueries> = luna_app::Slot::new();

#[derive(Default)]
pub(crate) struct AllQueries(HashMap<TypeId, Box<dyn Any + Send + Sync>>);

/// Every entity with a `T` and its value.
pub(crate) fn all<T: Component>(registry: &mut Registry) -> Vec<(Entity, T)> {
    let mut kept = ALL_QUERIES.take(registry).unwrap_or_default();
    let q = kept
        .0
        .entry(TypeId::of::<T>())
        .or_insert_with(|| Box::new(registry.query::<(Entity, &'static T)>()))
        .downcast_mut::<QueryState<(Entity, &'static T)>>()
        .unwrap();
    let mut out = Vec::new();
    q.for_each(registry, |(e, v)| out.push((e, *v)));
    ALL_QUERIES.put(registry, kept);
    out
}

/// The entity holding `UiSettings`: the `luna.ui` singleton.
pub fn settings_entity(registry: &mut Registry) -> Option<Entity> {
    let e = registry.find_singleton(UI)?;
    registry.get::<UiSettings>(e).is_some().then_some(e)
}

/// The screen root of the lowest layer (the lowest entity index among equals).
pub fn screen_root(registry: &mut Registry) -> Option<Entity> {
    let roots = all::<UiRoot>(registry);
    roots
        .into_iter()
        .filter(|(_, r)| r.kind == ROOT_SCREEN)
        .min_by_key(|(e, r)| (r.layer, e.index()))
        .map(|(e, _)| e)
}

/// Sizes the screen roots from the `Window` singleton of `luna.platform`; headless (no window)
/// they keep the size last set.
fn screen_from_window(registry: &mut Registry) {
    let platform = luna_platform_module::PLATFORM;
    let window = registry
        .find_singleton(platform)
        .and_then(|e| registry.get::<Window>(e));
    if let Some(&Window {
        width,
        height,
        scale,
    }) = window
    {
        set_screen_size(registry, [width, height], scale);
    }
}

/// Sets the logical size and scale of every screen root.
pub fn set_screen_size(registry: &mut Registry, size: [f32; 2], scale: f32) {
    for (e, r) in all::<UiRoot>(registry) {
        if r.kind == ROOT_SCREEN && (r.size != size || r.scale != scale) {
            *registry.get_mut::<UiRoot>(e).unwrap() = UiRoot { size, scale, ..r };
        }
    }
}
