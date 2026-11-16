//! `demo.ui`: a panel at the right of the screen showing the UI widgets in tabs (controls, static
//! widgets, layout, lists, text, graph, views, colour) and two hidden dialogs. It is Registry data an agent drives like any UI: the `demo.ui` singleton's
//! `DemoUi` names the widgets and the sections that group them, `ui.input.click`,
//! `platform.input.simulate` and component writes drive them, `luna-ui::UiEvent` records report
//! what they did.

use std::f32::consts::FRAC_PI_4;

use luna::luna_ecs::EventCursor;
use luna::luna_i18n::{LanguageChanged, Text, args, msg};
use luna::luna_renderer::{Camera, GpuTexture};
use luna::luna_scene::Transform;
use luna::luna_ui::text::{self, UiLabel, UiLabelSettings};
use luna::luna_ui::widgets::button::{UiButtonGroup, UiPressable, UiTextureButton, set_pressed};
use luna::luna_ui::widgets::color_picker::{UiColorPicker, UiColorPickerButton};
use luna::luna_ui::widgets::highlighter::{HIGHLIGHT_RULES_BLOB, UiCodeHighlighter};
use luna::luna_ui::widgets::menu::{
    CHECKABLE_CHECK_BOX, CHECKABLE_RADIO, UiMenuItem, add_check_item, add_item, add_separator,
    add_submenu_item,
};
use luna::luna_ui::widgets::menu_button::{
    UiOptionButton, button_popup, menu_bar_add_menu, option_add_item, option_clear, option_select,
};
use luna::luna_ui::widgets::range::{FILL_CLOCKWISE, UiProgress, UiRange, UiTextureProgress};
use luna::luna_ui::widgets::visuals;
use luna::luna_ui::{
    self, CELL_MODE_CHECK, GraphSlot, SIZE_EXPAND, SIZE_FILL, UiAspect, UiColorRect, UiFileDialog,
    UiFlow, UiFoldableGroup, UiGraphEdit, UiGraphElement, UiGrid, UiListItem, UiNinePatch, UiPlace,
    UiReferenceRect, UiRichText, UiScroll, UiSubViewportHost, UiTextEdit, UiTextureRect, UiTree,
    UiVideo, add_tab, attach_graph_element_to_frame, connect_graph_nodes, container_bar,
    create_tree_item, draw, item_cell, screen_root, select_item, set_cell_mode, set_column_title,
    set_current_tab, set_foldable_group, set_folded, set_graph_element_selected, set_graph_slot,
    set_item_cell, set_item_checked, set_item_text, set_scroll, set_selected_cell, set_size_flags,
    set_split_offset, set_tree_columns, style, text_edit,
};
use luna::{
    Component, Entity, Module, ModuleContext, ModuleError, ModuleManifest, Registry, Stage,
    component,
};

/// Name of the module and of its singleton.
pub const DEMO_UI: &str = "demo.ui";
/// The picture and the font the rich text label shows, as `luna.assets` paths.
pub const PICTURE: &str = "checker.png";
pub const FONT: &str = "fonts/Inter_Regular.woff2";
/// Width of the panel in the screen's logical units.
const WIDTH: f32 = 340.0;
const MARGIN: f32 = 8.0;
/// Least width of a section; a wide panel puts sections side by side.
const SECTION: f32 = 300.0;
/// The clip the video player plays, an imported asset: 3 s of a test pattern, 120 × 68, Ogg
/// Theora.
pub const CLIP: &str = "video/clip.ogv";

component! {
    /// The widgets of the demo's UI panel, on the `demo.ui` singleton: the panel, its tabs and
    /// their bar, a widget of each kind an agent drives, the sections that group the widgets of
    /// a kind (each a box to look at or screenshot), and two hidden dialog windows.
    #[derive(Default)]
    pub struct DemoUi {
        pub panel: Option<Entity>,
        pub tabs: Option<Entity>,
        pub tab_bar: Option<Entity>,
        pub language: Option<Entity>,
        pub button: Option<Entity>,
        pub check_box: Option<Entity>,
        pub option_button: Option<Entity>,
        pub menu_button: Option<Entity>,
        pub menu_bar_menu: Option<Entity>,
        pub slider: Option<Entity>,
        pub progress: Option<Entity>,
        pub spin_box: Option<Entity>,
        pub line_edit: Option<Entity>,
        pub color_button: Option<Entity>,
        pub item_list: Option<Entity>,
        pub tree: Option<Entity>,
        pub rich_text: Option<Entity>,
        pub rich_table: Option<Entity>,
        pub text_edit: Option<Entity>,
        pub code_edit: Option<Entity>,
        pub graph: Option<Entity>,
        pub color_picker: Option<Entity>,
        pub sub_viewport: Option<Entity>,
        pub video: Option<Entity>,
        pub joystick: Option<Entity>,
        pub buttons: Option<Entity>,
        pub ranges: Option<Entity>,
        pub inputs: Option<Entity>,
        pub menus: Option<Entity>,
        pub visuals: Option<Entity>,
        pub labels: Option<Entity>,
        pub containers: Option<Entity>,
        pub flow: Option<Entity>,
        pub scroll: Option<Entity>,
        pub split: Option<Entity>,
        pub foldables: Option<Entity>,
        pub tab_strip: Option<Entity>,
        pub dialog: Option<Entity>,
        pub file_dialog: Option<Entity>,
    }
}

/// The `demo.ui` module.
pub struct UiPanelModule;

impl Module for UiPanelModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(DEMO_UI, env!("CARGO_PKG_VERSION"))
            .docs_dir("examples/demo/docs/ui")
            .requires("luna.ui", "*")
            .requires("luna.platform", "*")
            .contract_components(&[DemoUi::NAME])
    }

    fn docs(&self) -> Vec<luna::luna_app::DocFile> {
        luna::luna_app::doc_files!("examples/demo/docs/ui")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        registry.register::<DemoUi>();
        let s = registry.singleton(DEMO_UI);
        let kept = registry.get::<DemoUi>(s).and_then(|d| d.panel);
        if !kept.is_some_and(|p| registry.contains(p)) {
            let ui = panel(registry).map_err(ModuleError::Failed)?;
            registry.insert(s, (ui,));
        }
        luna::luna_platform_module::set_title(registry, msg("demo.title"));
        let mut follow = Follow::default();
        ctx.add_system(Stage::Update, "demo.ui.language", move |w| {
            follow.run(w, s);
        });
        Ok(())
    }
}

/// What `demo.ui.language` keeps between frames.
#[derive(Default)]
struct Follow {
    /// Read to the end of the `UiEvent` channel.
    picks: Option<EventCursor>,
    /// Read to the end of `LanguageChanged`; none before the first run.
    switches: Option<EventCursor>,
    /// The language of each item of the menu.
    tags: Vec<String>,
}

impl Follow {
    /// The language menu's choice asks for that language. A language change, and the first run
    /// (a switch before it is not in the channel it starts reading), rebuild the text code built
    /// from messages (the flow's buttons). The menu lists the game's languages, and the active
    /// one by its tag when the game does not list it, and shows the active one.
    fn run(&mut self, registry: &mut Registry, s: Entity) {
        let Some(ui) = registry.get::<DemoUi>(s).copied() else {
            return;
        };
        let picks = (self.picks).get_or_insert_with(|| luna_ui::events::cursor(registry));
        let picked = luna_ui::events::read(registry, picks).unwrap_or_default();
        let selected = registry.intern("item_selected").0;
        for (ev, _) in picked {
            if ev.kind == selected && ev.source == ui.language {
                let tag = usize::try_from(ev.i[0]).ok().and_then(|i| self.tags.get(i));
                if let Some(tag) = tag {
                    let _ = luna::luna_i18n::set_language(registry, tag);
                }
            }
        }
        let changed = match &mut self.switches {
            Some(c) => registry
                .read_events(c)
                .map_or(true, |mut e| e.next().is_some()),
            None => {
                let id = registry.channel_id(LanguageChanged::NAME);
                self.switches = id.map(|id| registry.channel_cursor(id));
                true
            }
        };
        if changed && let Some(flow) = ui.flow {
            let _ = flow_buttons(registry, flow);
        }
        let Some(menu) = ui.language else {
            return;
        };
        let active = luna::luna_i18n::language(registry);
        let mut tags = luna::luna_i18n::languages(registry);
        if !tags.contains(&active) {
            tags.push(active.clone());
        }
        if tags != self.tags {
            let _ = language_items(registry, menu, &tags);
            self.tags = tags;
        }
        let at = self.tags.iter().position(|l| *l == active);
        let at = at.map_or(-1, |i| i as i32);
        if registry
            .get::<UiOptionButton>(menu)
            .is_some_and(|o| o.selected != at)
        {
            let _ = option_select(registry, menu, at);
        }
    }
}

/// The menu's items: each listed language by its own name, one the game does not list by its
/// tag.
fn language_items(registry: &mut Registry, menu: Entity, tags: &[String]) -> Result<(), String> {
    option_clear(registry, menu)?;
    let listed = luna::luna_i18n::languages(registry);
    for (i, tag) in tags.iter().enumerate() {
        let name: Text = match listed.contains(tag) {
            true => msg(format!("demo.language.{tag}")).into(),
            false => tag.as_str().into(),
        };
        option_add_item(registry, menu, name, None, i as i64)?;
    }
    Ok(())
}

/// The flow's buttons, one per word of `demo.containers.flow` in the active language, in place
/// of the ones it had.
fn flow_buttons(registry: &mut Registry, flow: Entity) -> Result<(), String> {
    for old in luna_ui::tree::children(registry, flow) {
        registry.despawn(old);
    }
    let words = luna::luna_i18n::text(registry, "demo.containers.flow", args! {});
    for word in words.split_whitespace() {
        add_text(registry, "button", flow, word)?;
    }
    Ok(())
}

/// A row under the panel's heading: a label and an option button listing the game's languages,
/// which `demo.ui.language` fills.
fn language_menu(registry: &mut Registry, body: Entity) -> Result<Entity, String> {
    let row = add(registry, "hbox", body)?;
    add_text(registry, "label", row, msg("demo.language"))?;
    add(registry, "option_button", row)
}

/// Spawns `kind` last under `parent`.
fn add(registry: &mut Registry, kind: &str, parent: Entity) -> Result<Entity, String> {
    luna_ui::spawn(registry, kind, Some(parent))
}

/// Spawns `kind` under `parent` showing `s`.
fn add_text(
    registry: &mut Registry,
    kind: &str,
    parent: Entity,
    s: impl Into<Text>,
) -> Result<Entity, String> {
    let e = add(registry, kind, parent)?;
    text::set_text(registry, e, s);
    Ok(e)
}

fn min_size(registry: &mut Registry, e: Entity, size: [f32; 2]) {
    if let Some(p) = registry.get_mut::<UiPlace>(e) {
        p.min_size = size;
    }
}

fn fill(registry: &mut Registry, e: Entity, axis: usize) -> Result<(), String> {
    set_size_flags(registry, e, axis, SIZE_FILL | SIZE_EXPAND)
}

/// A tab page of `tabs` named `name`: a vertical scroll over a flow of sections, which stack in
/// a narrow panel and sit side by side in a wide one.
fn page(registry: &mut Registry, tabs: Entity, name: impl Into<Text>) -> Result<Entity, String> {
    let p = add_text(registry, "scroll_container", tabs, name)?;
    registry.get_mut::<UiScroll>(p).unwrap().horizontal_mode = luna_ui::SCROLL_MODE_DISABLED;
    let flow = add(registry, "hflow", p)?;
    fill(registry, flow, 0)?;
    Ok(flow)
}

/// A titled box of widgets in a page.
fn section(
    registry: &mut Registry,
    page: Entity,
    title: impl Into<Text>,
) -> Result<Entity, String> {
    let s = add(registry, "vbox", page)?;
    min_size(registry, s, [SECTION, 0.0]);
    fill(registry, s, 0)?;
    add_text(registry, "label", s, title)?;
    Ok(s)
}

/// A `size` × `size` texture of `cells` × `cells` squares in colours `a` and `b`.
fn checker(registry: &mut Registry, size: u32, cells: u32, a: [u8; 4], b: [u8; 4]) -> Entity {
    let cell = size / cells;
    let rgba = (0..size * size)
        .flat_map(|i| match (i % size / cell + i / size / cell) % 2 {
            0 => a,
            _ => b,
        })
        .collect();
    draw::spawn_texture(registry, size, size, rgba)
}

/// Builds the panel on the screen root and the hidden dialogs.
fn panel(registry: &mut Registry) -> Result<DemoUi, String> {
    let root = screen_root(registry).ok_or("no screen root")?;
    let panel = add(registry, "panel_container", root)?;
    // Along the right edge, `WIDTH` wide, `MARGIN` from the screen's edges; wider text (a longer
    // language) widens it leftward, so it stays on the screen.
    let place = registry.get_mut::<UiPlace>(panel).unwrap();
    place.anchors = [1.0, 0.0, 1.0, 1.0];
    place.offsets = [-WIDTH - MARGIN, MARGIN, -MARGIN, -MARGIN];
    place.grow[0] = luna_ui::GROW_BEGIN;
    let body = add(registry, "vbox", panel)?;
    add_text(registry, "label", body, msg("demo.panel.title"))?;
    let language = language_menu(registry, body)?;
    let tabs = add(registry, "tab_container", body)?;
    fill(registry, tabs, 1)?;
    let mut ui = DemoUi {
        panel: Some(panel),
        tabs: Some(tabs),
        tab_bar: Some(container_bar(registry, tabs)),
        language: Some(language),
        ..DemoUi::default()
    };
    let light = [200, 200, 210, 255];
    let dark = [70, 80, 100, 255];
    let tex = checker(registry, 64, 8, light, dark);

    let p = page(registry, tabs, msg("demo.tab.controls"))?;
    controls(registry, &mut ui, p, tex)?;
    let p = page(registry, tabs, msg("demo.tab.static"))?;
    statics(registry, &mut ui, p, tex)?;
    let p = page(registry, tabs, msg("demo.tab.layout"))?;
    layout(registry, &mut ui, p)?;
    let p = page(registry, tabs, msg("demo.tab.lists"))?;
    lists(registry, &mut ui, p, tex)?;
    let p = page(registry, tabs, msg("demo.tab.texts"))?;
    texts(registry, &mut ui, p)?;
    let p = page(registry, tabs, msg("demo.tab.graph"))?;
    graph(registry, &mut ui, p)?;
    let p = page(registry, tabs, msg("demo.tab.views"))?;
    views(registry, &mut ui, p)?;
    let colour = page(registry, tabs, msg("demo.tab.colour"))?;
    let picker = add(registry, "color_picker", colour)?;
    registry.get_mut::<UiColorPicker>(picker).unwrap().color = [0.25, 0.6, 0.95, 1.0];
    ui.color_picker = Some(picker);

    let dialog = luna_ui::spawn(registry, "confirmation_dialog", None)?;
    let question = msg("demo.dialog.drop_spheres").with(args! { count: 20 });
    text::set_text(registry, dialog, question);
    ui.dialog = Some(dialog);
    let files = luna_ui::spawn(registry, "file_dialog", None)?;
    registry.get_mut::<UiFileDialog>(files).unwrap().file_mode = luna_ui::FILE_MODE_OPEN_FILE;
    ui.file_dialog = Some(files);
    Ok(ui)
}

fn controls(
    registry: &mut Registry,
    ui: &mut DemoUi,
    page: Entity,
    tex: Entity,
) -> Result<(), String> {
    let s = section(registry, page, msg("demo.controls.buttons"))?;
    ui.buttons = Some(s);
    ui.button = Some(add_text(registry, "button", s, msg("demo.controls.press"))?);
    let check_box = msg("demo.controls.check_box");
    ui.check_box = Some(add_text(registry, "check_box", s, check_box)?);
    let on = add_text(
        registry,
        "check_button",
        s,
        msg("demo.controls.check_button"),
    )?;
    set_pressed(registry, on, true);
    add_text(registry, "link_button", s, msg("demo.controls.link"))?;
    let row = add(registry, "hbox", s)?;
    let group = registry.spawn((UiButtonGroup::default(),));
    for (i, name) in ["low", "mid", "high"].into_iter().enumerate() {
        let r = add_text(
            registry,
            "check_box",
            row,
            msg(format!("demo.controls.{name}")),
        )?;
        registry.get_mut::<UiPressable>(r).unwrap().group = Some(group);
        if i == 1 {
            set_pressed(registry, r, true);
        }
    }
    let pressed = checker(registry, 32, 4, [255, 200, 80, 255], [120, 80, 20, 255]);
    let tb = add(registry, "texture_button", row)?;
    let b = registry.get_mut::<UiTextureButton>(tb).unwrap();
    (b.normal, b.hover, b.pressed) = (Some(tex), Some(pressed), Some(pressed));
    min_size(registry, tb, [32.0, 32.0]);

    let s = section(registry, page, msg("demo.controls.ranges"))?;
    ui.ranges = Some(s);
    let slider = add(registry, "hslider", s)?;
    registry.get_mut::<UiRange>(slider).unwrap().value = 40.0;
    let progress = add(registry, "progress_bar", s)?;
    registry.get_mut::<UiRange>(progress).unwrap().share = Some(slider);
    let waiting = add(registry, "progress_bar", s)?;
    registry
        .get_mut::<UiProgress>(waiting)
        .unwrap()
        .indeterminate = true;
    let bar = add(registry, "hscroll_bar", s)?;
    let r = registry.get_mut::<UiRange>(bar).unwrap();
    (r.page, r.value) = (25.0, 30.0);
    let row = add(registry, "hbox", s)?;
    let v = add(registry, "vslider", row)?;
    registry.get_mut::<UiRange>(v).unwrap().value = 70.0;
    min_size(registry, v, [0.0, 96.0]);
    let vb = add(registry, "vscroll_bar", row)?;
    registry.get_mut::<UiRange>(vb).unwrap().page = 40.0;
    let ring = add(registry, "texture_progress_bar", row)?;
    let fg = checker(registry, 64, 2, [90, 200, 120, 255], [40, 150, 90, 255]);
    let t = registry.get_mut::<UiTextureProgress>(ring).unwrap();
    (t.under, t.progress, t.fill_mode) = (Some(tex), Some(fg), FILL_CLOCKWISE);
    registry.get_mut::<UiRange>(ring).unwrap().value = 65.0;
    ui.slider = Some(slider);
    ui.progress = Some(progress);

    let s = section(registry, page, msg("demo.controls.fields"))?;
    ui.inputs = Some(s);
    ui.spin_box = Some(add(registry, "spin_box", s)?);
    // A text field's message is its placeholder; what the player types is never translated.
    let line_edit = add_text(registry, "line_edit", s, msg("demo.controls.type_here"))?;
    ui.line_edit = Some(line_edit);

    let s = section(registry, page, msg("demo.controls.menus"))?;
    ui.menus = Some(s);
    let bar = add(registry, "menu_bar", s)?;
    for (title, items) in [
        ("scene", ["new", "open", "save"]),
        ("view", ["wireframe", "lights", "physics"]),
    ] {
        let menu = menu_bar_add_menu(registry, bar, msg(format!("demo.menu.{title}")))?;
        let popup = button_popup(registry, menu)?;
        for item in items {
            add_item(registry, popup, msg(format!("demo.menu.{item}")), -1)?;
        }
        ui.menu_bar_menu.get_or_insert(menu);
    }
    let option_button = add(registry, "option_button", s)?;
    for (id, item) in ["small", "medium", "large"].into_iter().enumerate() {
        let item = msg(format!("demo.controls.{item}"));
        option_add_item(registry, option_button, item, None, id as i64)?;
    }
    ui.option_button = Some(option_button);
    let menu_button = add_text(registry, "menu_button", s, msg("demo.controls.menu_button"))?;
    let popup = button_popup(registry, menu_button)?;
    add_item(registry, popup, msg("demo.controls.drop_box"), -1)?;
    let show_grid = msg("demo.controls.show_grid");
    let grid = add_check_item(registry, popup, show_grid, -1, CHECKABLE_CHECK_BOX)?;
    registry.get_mut::<UiMenuItem>(grid).unwrap().checked = true;
    add_separator(registry, popup, msg("demo.controls.quality"), -1)?;
    for q in ["fast", "fine"] {
        let item = msg(format!("demo.controls.{q}"));
        let r = add_check_item(registry, popup, item, -1, CHECKABLE_RADIO)?;
        registry.get_mut::<UiMenuItem>(r).unwrap().checked = q == "fine";
    }
    let recent = luna_ui::spawn(registry, "popup_menu", None)?;
    // A file name, shown as written in every language.
    add_item(registry, recent, "scene.json", -1)?;
    add_submenu_item(registry, popup, msg("demo.controls.recent"), recent, -1)?;
    ui.menu_button = Some(menu_button);
    let color_button = add(registry, "color_picker_button", s)?;
    min_size(registry, color_button, [0.0, 24.0]);
    registry
        .get_mut::<UiColorPickerButton>(color_button)
        .unwrap()
        .color = [0.9, 0.45, 0.2, 1.0];
    ui.color_button = Some(color_button);
    Ok(())
}

fn statics(
    registry: &mut Registry,
    ui: &mut DemoUi,
    page: Entity,
    tex: Entity,
) -> Result<(), String> {
    let s = section(registry, page, msg("demo.static.widgets"))?;
    ui.visuals = Some(s);
    let row = add(registry, "hbox", s)?;
    let c = add(registry, "color_rect", row)?;
    registry.get_mut::<UiColorRect>(c).unwrap().color = [0.2, 0.6, 1.0, 1.0];
    let r = add(registry, "reference_rect", row)?;
    *registry.get_mut::<UiReferenceRect>(r).unwrap() = UiReferenceRect {
        border_color: [1.0, 0.3, 0.3, 1.0],
        border_width: 2.0,
        editor_only: false,
    };
    let p = add(registry, "panel", row)?;
    add(registry, "vseparator", row)?;
    let t = add(registry, "texture_rect", row)?;
    *registry.get_mut::<UiTextureRect>(t).unwrap() = UiTextureRect {
        texture: Some(tex),
        expand_mode: visuals::EXPAND_IGNORE_SIZE,
        stretch_mode: visuals::STRETCH_SCALE,
        ..Default::default()
    };
    let n = add(registry, "nine_patch_rect", row)?;
    let nine = registry.get_mut::<UiNinePatch>(n).unwrap();
    (nine.texture, nine.patch_margins) = (Some(tex), [16; 4]);
    nine.axis_stretch = [style::AXIS_TILE; 2];
    for e in [c, r, p, t] {
        min_size(registry, e, [48.0, 48.0]);
    }
    min_size(registry, n, [80.0, 48.0]);
    add(registry, "hseparator", s)?;

    let s = section(registry, page, msg("demo.static.labels"))?;
    ui.labels = Some(s);
    let wrapped = add_text(registry, "label", s, msg("demo.static.wrapped"))?;
    let look = registry.spawn((UiLabelSettings {
        outline_size: 3.0,
        outline_color: [0.1, 0.1, 0.3, 1.0],
        shadow_color: [0.0, 0.0, 0.0, 0.6],
        shadow_offset: [2.0, 2.0],
        font_size: 18.0,
        ..Default::default()
    },));
    let l = registry.get_mut::<UiLabel>(wrapped).unwrap();
    (l.autowrap, l.settings) = (text::AUTOWRAP_WORD_SMART, Some(look));
    let cut = add_text(registry, "label", s, msg("demo.static.cut"))?;
    registry.get_mut::<UiLabel>(cut).unwrap().overrun = text::OVERRUN_TRIM_ELLIPSIS;
    registry.get_mut::<UiLabel>(cut).unwrap().clip_text = true;
    min_size(registry, cut, [1.0, 0.0]);

    let s = section(registry, page, msg("demo.containers"))?;
    ui.containers = Some(s);
    let margin = add(registry, "margin", s)?;
    for side in ["margin_left", "margin_top", "margin_right", "margin_bottom"] {
        style::set_override(registry, margin, side, style::ThemeValue::Constant(8))?;
    }
    let boxed = add(registry, "panel_container", margin)?;
    let grid = add(registry, "grid", boxed)?;
    registry.get_mut::<UiGrid>(grid).unwrap().columns = 3;
    for i in 0..6 {
        let label = msg("demo.containers.grid_button").with(args! { index: i });
        add_text(registry, "button", grid, label)?;
    }
    let flow = add(registry, "hflow", s)?;
    registry.get_mut::<UiFlow>(flow).unwrap().alignment = 1;
    flow_buttons(registry, flow)?;
    ui.flow = Some(flow);
    let aspect = add(registry, "aspect", s)?;
    registry.get_mut::<UiAspect>(aspect).unwrap().ratio = 2.0;
    min_size(registry, aspect, [0.0, 60.0]);
    let wide = add(registry, "color_rect", aspect)?;
    registry.get_mut::<UiColorRect>(wide).unwrap().color = [0.9, 0.5, 0.2, 1.0];
    Ok(())
}

fn layout(registry: &mut Registry, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(registry, page, msg("demo.layout.scroll"))?;
    ui.scroll = Some(s);
    let sc = add(registry, "scroll_container", s)?;
    min_size(registry, sc, [0.0, 110.0]);
    let inner = add(registry, "vbox", sc)?;
    for i in 0..12 {
        let row = msg("demo.layout.row").with(args! { index: i });
        add_text(registry, "label", inner, row)?;
    }
    set_scroll(registry, sc, 1, 60)?;

    let s = section(registry, page, msg("demo.layout.split"))?;
    ui.split = Some(s);
    let split = add(registry, "hsplit", s)?;
    min_size(registry, split, [0.0, 80.0]);
    for side in ["left", "right"] {
        let p = add(registry, "panel_container", split)?;
        add_text(registry, "label", p, msg(format!("demo.layout.{side}")))?;
    }
    set_split_offset(registry, split, 0, 40)?;

    let s = section(registry, page, msg("demo.layout.foldables"))?;
    ui.foldables = Some(s);
    let group = registry.spawn((UiFoldableGroup::default(),));
    for (title, folded) in [("physics", false), ("rendering", true), ("audio", true)] {
        let title = msg(format!("demo.layout.{title}"));
        let f = add_text(registry, "foldable", s, title.clone())?;
        let body = msg("demo.layout.settings").with(args! { title: title });
        add_text(registry, "label", f, body)?;
        set_foldable_group(registry, f, Some(group))?;
        set_folded(registry, f, folded)?;
    }

    let s = section(registry, page, msg("demo.layout.tab_bar"))?;
    ui.tab_strip = Some(s);
    let bar = add(registry, "tab_bar", s)?;
    for title in ["scene", "physics", "lights"] {
        add_tab(registry, bar, msg(format!("demo.layout.tab.{title}")))?;
    }
    set_current_tab(registry, bar, 1)?;
    Ok(())
}

fn lists(
    registry: &mut Registry,
    ui: &mut DemoUi,
    page: Entity,
    tex: Entity,
) -> Result<(), String> {
    let s = section(registry, page, msg("demo.lists.item_list"))?;
    let item_list = add(registry, "item_list", s)?;
    min_size(registry, item_list, [0.0, 120.0]);
    let mut items = vec![];
    for item in ["sphere", "box", "capsule", "cloth", "hair"] {
        let it = add_text(
            registry,
            "list_item",
            item_list,
            msg(format!("demo.lists.{item}")),
        )?;
        registry.get_mut::<UiListItem>(it).unwrap().icon = Some(tex);
        registry.get_mut::<UiListItem>(it).unwrap().icon_region = [0.0, 0.0, 16.0, 16.0];
        items.push(it);
    }
    select_item(registry, item_list, items[1], true)?;
    ui.item_list = Some(item_list);

    let s = section(registry, page, msg("demo.lists.tree"))?;
    let tree = add(registry, "tree", s)?;
    min_size(registry, tree, [0.0, 250.0]);
    set_tree_columns(registry, tree, 2)?;
    registry
        .get_mut::<UiTree>(tree)
        .unwrap()
        .column_titles_visible = true;
    set_column_title(registry, tree, 0, msg("demo.lists.node"))?;
    set_column_title(registry, tree, 1, msg("demo.lists.visible"))?;
    // Every name can be renamed in place; a renamed one keeps what the player wrote.
    let item =
        |registry: &mut Registry, parent: Option<Entity>, name: &str| -> Result<Entity, String> {
            let it = create_tree_item(registry, tree, parent, -1)?;
            set_item_text(registry, it, 0, msg(format!("demo.lists.{name}")))?;
            let mut cell = item_cell(registry, it, 0)?;
            cell.editable = true;
            set_item_cell(registry, it, 0, cell)?;
            Ok(it)
        };
    let scene = item(registry, None, "scene")?;
    for (group, kids) in [
        ("bodies", ["ground", "pyramid"]),
        ("lights", ["sun", "lamps"]),
    ] {
        let g = item(registry, Some(scene), group)?;
        for k in kids {
            let c = item(registry, Some(g), k)?;
            set_cell_mode(registry, c, 1, CELL_MODE_CHECK)?;
            set_item_checked(registry, c, 1, k != "lamps")?;
            if k == "sun" {
                set_selected_cell(registry, c, 0)?;
            }
        }
    }
    ui.tree = Some(tree);
    Ok(())
}

fn texts(registry: &mut Registry, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(registry, page, msg("demo.texts.rich"))?;
    let rich_text = add(registry, "rich_text_label", s)?;
    registry.get_mut::<UiRichText>(rich_text).unwrap().bbcode = true;
    min_size(registry, rich_text, [0.0, 120.0]);
    // Its message names `PICTURE` and `FONT`.
    text::set_text(registry, rich_text, msg("demo.rich_text"));
    ui.rich_text = Some(rich_text);
    let table = add(registry, "rich_text_label", s)?;
    registry.get_mut::<UiRichText>(table).unwrap().bbcode = true;
    min_size(registry, table, [0.0, 110.0]);
    text::set_text(registry, table, msg("demo.rich_table"));
    ui.rich_table = Some(table);

    let s = section(registry, page, msg("demo.texts.text_edit"))?;
    let text_edit_e = add(registry, "text_edit", s)?;
    min_size(registry, text_edit_e, [0.0, 90.0]);
    text_edit(registry, text_edit_e, |t| {
        t.set_text("A text edit with a selection\nand carets on\nseveral lines.");
        t.select((0, 2), (0, 11), 0);
        t.add_caret(1, 4);
        t.add_caret(2, 7);
    });
    registry
        .get_mut::<UiTextEdit>(text_edit_e)
        .unwrap()
        .caret_force_displayed = true;
    ui.text_edit = Some(text_edit_e);

    let s = section(registry, page, msg("demo.texts.code_edit"))?;
    let code = add(registry, "code_edit", s)?;
    min_size(registry, code, [0.0, 130.0]);
    registry.insert(
        code,
        (UiCodeHighlighter {
            number_color: [0.63, 1.0, 0.88, 1.0],
            symbol_color: [0.67, 0.79, 1.0, 1.0],
            function_color: [0.34, 0.7, 1.0, 1.0],
            member_variable_color: [0.74, 0.88, 1.0, 1.0],
            uint_suffix: false,
        },),
    );
    let rules = registry.register_blob(HIGHLIGHT_RULES_BLOB);
    let keywords = "keyword 1 0.44 0.52 1 fn let mut for in if else return\n\
                    region 0.8 0.81 0.82 0.5 //";
    registry.set_blob(code, rules, keywords.as_bytes().to_vec());
    text_edit(registry, code, |t| {
        t.set_text(
            "// Spin every body a little.\nfn spin(bodies: &mut [Body]) {\n    \
             for b in bodies {\n        b.turn(0.25);\n    }\n}",
        )
    });
    ui.code_edit = Some(code);
    Ok(())
}

fn graph(registry: &mut Registry, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let graph = add(registry, "graph_edit", page)?;
    min_size(registry, graph, [SECTION, 320.0]);
    fill(registry, graph, 0)?;
    registry.get_mut::<UiGraphEdit>(graph).unwrap().show_menu = false;
    let mut nodes = vec![];
    for (i, title) in ["input", "mix", "output"].into_iter().enumerate() {
        let title = msg(format!("demo.graph.{title}"));
        let n = add_text(registry, "graph_node", graph, title.clone())?;
        registry
            .get_mut::<UiGraphElement>(n)
            .unwrap()
            .position_offset = [30.0 + 150.0 * i as f32, 60.0 + 50.0 * (i % 2) as f32];
        let port = msg("demo.graph.port").with(args! { title: title });
        add_text(registry, "label", n, port)?;
        let slot = GraphSlot {
            enable_left: i > 0,
            enable_right: i < 2,
            ..GraphSlot::default()
        };
        set_graph_slot(registry, n, 0, slot)?;
        nodes.push(n);
    }
    connect_graph_nodes(registry, graph, nodes[0], 0, nodes[1], 0, false)?;
    connect_graph_nodes(registry, graph, nodes[1], 0, nodes[2], 0, false)?;
    let frame = add_text(registry, "graph_frame", graph, msg("demo.graph.sources"))?;
    attach_graph_element_to_frame(registry, nodes[0], frame)?;
    set_graph_element_selected(registry, nodes[1], true)?;
    ui.graph = Some(graph);
    Ok(())
}

fn views(registry: &mut Registry, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(registry, page, msg("demo.views.sub_viewport"))?;
    let target = registry.spawn((GpuTexture {
        width: 320,
        height: 180,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    // From the side and above, looking at the pyramid.
    let turn = glam::Quat::from_rotation_y(FRAC_PI_4) * glam::Quat::from_rotation_x(-0.25);
    let pose = Transform {
        rotation: turn.to_array(),
        ..Transform::from_translation([14.0, 7.0, 14.0])
    };
    let camera = Camera {
        target: Some(target),
        ..Camera::default()
    };
    registry.spawn((pose, camera));
    let host = add(registry, "sub_viewport_container", s)?;
    let h = registry.get_mut::<UiSubViewportHost>(host).unwrap();
    (h.root, h.stretch) = (Some(target), true);
    min_size(registry, host, [SECTION, 168.0]);
    ui.sub_viewport = Some(host);

    let s = section(registry, page, msg("demo.views.video"))?;
    let video = add(registry, "video_player", s)?;
    // Its stream is the clip's asset, which the App points it at once the clip is imported.
    let v = registry.get_mut::<UiVideo>(video).unwrap();
    (v.playing, v.looping, v.expand) = (true, true, true);
    min_size(registry, video, [240.0, 136.0]);
    ui.video = Some(video);

    let s = section(registry, page, msg("demo.views.joystick"))?;
    let joystick = add(registry, "virtual_joystick", s)?;
    min_size(registry, joystick, [150.0, 150.0]);
    ui.joystick = Some(joystick);
    Ok(())
}
