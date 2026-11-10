//! `demo.ui`: a panel at the right of the screen showing the UI widgets in tabs (controls, static
//! widgets, layout, lists, text, graph, views, colour) and two hidden dialogs. It is World data an agent drives like any UI: the `demo.ui` singleton's
//! `DemoUi` names the widgets and the sections that group them, `ui.input.click`,
//! `platform.input.simulate` and component writes drive them, `luna-ui::UiEvent` records report
//! what they did.

use std::f32::consts::FRAC_PI_4;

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
use luna::luna_ui::widgets::menu_button::{button_popup, menu_bar_add_menu, option_add_item};
use luna::luna_ui::widgets::range::{FILL_CLOCKWISE, UiProgress, UiRange, UiTextureProgress};
use luna::luna_ui::widgets::visuals;
use luna::luna_ui::{
    self, CELL_MODE_CHECK, GraphSlot, NAME_BLOB, SIZE_EXPAND, SIZE_FILL, UiAspect, UiColorRect,
    UiFileDialog, UiFlow, UiFoldableGroup, UiGraphEdit, UiGraphElement, UiGrid, UiListItem,
    UiNinePatch, UiPlace, UiReferenceRect, UiRichText, UiScroll, UiSubViewportHost, UiTextEdit,
    UiTextureRect, UiTree, UiVideo, UiVideoStream, add_tab, attach_graph_element_to_frame,
    connect_graph_nodes, container_bar, create_tree_item, draw, item_cell, screen_root,
    select_item, set_cell_mode, set_column_title, set_current_tab, set_foldable_group, set_folded,
    set_graph_element_selected, set_graph_slot, set_item_cell, set_item_checked, set_item_text,
    set_scroll, set_selected_cell, set_size_flags, set_split_offset, set_tree_columns, style,
    text_edit,
};
use luna::{
    Component, Entity, Module, ModuleContext, ModuleError, ModuleManifest, World, component,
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
/// The clip the video player plays: 3 s of a test pattern, 120 × 68, Ogg Theora.
const CLIP: &[u8] = include_bytes!("../assets/video/clip.ogv");

component! {
    /// The widgets of the demo's UI panel, on the `demo.ui` singleton: the panel, its tabs and
    /// their bar, a widget of each kind an agent drives, the sections that group the widgets of
    /// a kind (each a box to look at or screenshot), and two hidden dialog windows.
    #[derive(Default)]
    pub struct DemoUi {
        pub panel: Option<Entity>,
        pub tabs: Option<Entity>,
        pub tab_bar: Option<Entity>,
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
            .docs_dir("crates/luna-demo/docs")
            .requires("luna.ui", "*")
            .contract_components(&[DemoUi::NAME])
    }

    fn docs(&self) -> Vec<luna::luna_app::DocFile> {
        vec![(
            "crates/luna-demo/docs/ui.luna",
            include_str!("../docs/ui.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.register::<DemoUi>();
        let s = world.singleton(DEMO_UI);
        let kept = world.get::<DemoUi>(s).and_then(|d| d.panel);
        if !kept.is_some_and(|p| world.contains(p)) {
            let ui = panel(world).map_err(ModuleError::Failed)?;
            world.insert(s, (ui,));
        }
        Ok(())
    }
}

/// Spawns `kind` last under `parent`.
fn add(world: &mut World, kind: &str, parent: Entity) -> Result<Entity, String> {
    luna_ui::spawn(world, kind, Some(parent))
}

/// Spawns `kind` under `parent` showing `text`.
fn add_text(world: &mut World, kind: &str, parent: Entity, s: &str) -> Result<Entity, String> {
    let e = add(world, kind, parent)?;
    text::set_text(world, e, s);
    Ok(e)
}

fn min_size(world: &mut World, e: Entity, size: [f32; 2]) {
    if let Some(p) = world.get_mut::<UiPlace>(e) {
        p.min_size = size;
    }
}

fn fill(world: &mut World, e: Entity, axis: usize) -> Result<(), String> {
    set_size_flags(world, e, axis, SIZE_FILL | SIZE_EXPAND)
}

/// A tab page of `tabs` named `name`: a vertical scroll over a flow of sections, which stack in
/// a narrow panel and sit side by side in a wide one.
fn page(world: &mut World, tabs: Entity, name: &str) -> Result<Entity, String> {
    let p = add(world, "scroll_container", tabs)?;
    let blob = world.register_blob(NAME_BLOB);
    world.set_blob(p, blob, name.as_bytes().to_vec());
    world.get_mut::<UiScroll>(p).unwrap().horizontal_mode = luna_ui::SCROLL_MODE_DISABLED;
    let flow = add(world, "hflow", p)?;
    fill(world, flow, 0)?;
    Ok(flow)
}

/// A titled box of widgets in a page.
fn section(world: &mut World, page: Entity, title: &str) -> Result<Entity, String> {
    let s = add(world, "vbox", page)?;
    min_size(world, s, [SECTION, 0.0]);
    fill(world, s, 0)?;
    add_text(world, "label", s, title)?;
    Ok(s)
}

/// A `size` × `size` texture of `cells` × `cells` squares in colours `a` and `b`.
fn checker(world: &mut World, size: u32, cells: u32, a: [u8; 4], b: [u8; 4]) -> Entity {
    let cell = size / cells;
    let rgba = (0..size * size)
        .flat_map(|i| match (i % size / cell + i / size / cell) % 2 {
            0 => a,
            _ => b,
        })
        .collect();
    draw::spawn_texture(world, size, size, rgba)
}

/// Builds the panel on the screen root and the hidden dialogs.
fn panel(world: &mut World) -> Result<DemoUi, String> {
    let root = screen_root(world).ok_or("no screen root")?;
    let panel = add(world, "panel_container", root)?;
    // Along the right edge, `WIDTH` wide, `MARGIN` from the screen's edges.
    let place = world.get_mut::<UiPlace>(panel).unwrap();
    place.anchors = [1.0, 0.0, 1.0, 1.0];
    place.offsets = [-WIDTH - MARGIN, MARGIN, -MARGIN, -MARGIN];
    let body = add(world, "vbox", panel)?;
    add_text(world, "label", body, "luna UI")?;
    let tabs = add(world, "tab_container", body)?;
    fill(world, tabs, 1)?;
    let mut ui = DemoUi {
        panel: Some(panel),
        tabs: Some(tabs),
        tab_bar: Some(container_bar(world, tabs)),
        ..DemoUi::default()
    };
    let light = [200, 200, 210, 255];
    let dark = [70, 80, 100, 255];
    let tex = checker(world, 64, 8, light, dark);

    let p = page(world, tabs, "Controls")?;
    controls(world, &mut ui, p, tex)?;
    let p = page(world, tabs, "Static")?;
    statics(world, &mut ui, p, tex)?;
    let p = page(world, tabs, "Layout")?;
    layout(world, &mut ui, p)?;
    let p = page(world, tabs, "Lists")?;
    lists(world, &mut ui, p, tex)?;
    let p = page(world, tabs, "Text")?;
    texts(world, &mut ui, p)?;
    let p = page(world, tabs, "Graph")?;
    graph(world, &mut ui, p)?;
    let p = page(world, tabs, "Views")?;
    views(world, &mut ui, p)?;
    let colour = page(world, tabs, "Colour")?;
    let picker = add(world, "color_picker", colour)?;
    world.get_mut::<UiColorPicker>(picker).unwrap().color = [0.25, 0.6, 0.95, 1.0];
    ui.color_picker = Some(picker);

    let dialog = luna_ui::spawn(world, "confirmation_dialog", None)?;
    text::set_text(world, dialog, "Drop 20 more spheres into the scene?");
    ui.dialog = Some(dialog);
    let files = luna_ui::spawn(world, "file_dialog", None)?;
    world.get_mut::<UiFileDialog>(files).unwrap().file_mode = luna_ui::FILE_MODE_OPEN_FILE;
    ui.file_dialog = Some(files);
    Ok(ui)
}

fn controls(world: &mut World, ui: &mut DemoUi, page: Entity, tex: Entity) -> Result<(), String> {
    let s = section(world, page, "Buttons")?;
    ui.buttons = Some(s);
    ui.button = Some(add_text(world, "button", s, "Press me")?);
    ui.check_box = Some(add_text(world, "check_box", s, "Check box")?);
    let on = add_text(world, "check_button", s, "Check button")?;
    set_pressed(world, on, true);
    add_text(world, "link_button", s, "A link button")?;
    let row = add(world, "hbox", s)?;
    let group = world.spawn((UiButtonGroup::default(),));
    for (i, name) in ["Low", "Mid", "High"].into_iter().enumerate() {
        let r = add_text(world, "check_box", row, name)?;
        world.get_mut::<UiPressable>(r).unwrap().group = Some(group);
        if i == 1 {
            set_pressed(world, r, true);
        }
    }
    let pressed = checker(world, 32, 4, [255, 200, 80, 255], [120, 80, 20, 255]);
    let tb = add(world, "texture_button", row)?;
    let b = world.get_mut::<UiTextureButton>(tb).unwrap();
    (b.normal, b.hover, b.pressed) = (Some(tex), Some(pressed), Some(pressed));
    min_size(world, tb, [32.0, 32.0]);

    let s = section(world, page, "Ranges")?;
    ui.ranges = Some(s);
    let slider = add(world, "hslider", s)?;
    world.get_mut::<UiRange>(slider).unwrap().value = 40.0;
    let progress = add(world, "progress_bar", s)?;
    world.get_mut::<UiRange>(progress).unwrap().share = Some(slider);
    let waiting = add(world, "progress_bar", s)?;
    world.get_mut::<UiProgress>(waiting).unwrap().indeterminate = true;
    let bar = add(world, "hscroll_bar", s)?;
    let r = world.get_mut::<UiRange>(bar).unwrap();
    (r.page, r.value) = (25.0, 30.0);
    let row = add(world, "hbox", s)?;
    let v = add(world, "vslider", row)?;
    world.get_mut::<UiRange>(v).unwrap().value = 70.0;
    min_size(world, v, [0.0, 96.0]);
    let vb = add(world, "vscroll_bar", row)?;
    world.get_mut::<UiRange>(vb).unwrap().page = 40.0;
    let ring = add(world, "texture_progress_bar", row)?;
    let fg = checker(world, 64, 2, [90, 200, 120, 255], [40, 150, 90, 255]);
    let t = world.get_mut::<UiTextureProgress>(ring).unwrap();
    (t.under, t.progress, t.fill_mode) = (Some(tex), Some(fg), FILL_CLOCKWISE);
    world.get_mut::<UiRange>(ring).unwrap().value = 65.0;
    ui.slider = Some(slider);
    ui.progress = Some(progress);

    let s = section(world, page, "Text fields")?;
    ui.inputs = Some(s);
    ui.spin_box = Some(add(world, "spin_box", s)?);
    let line_edit = add(world, "line_edit", s)?;
    let placeholder = world.register_blob(luna_ui::widgets::line_edit::PLACEHOLDER_BLOB);
    world.set_blob(line_edit, placeholder, b"Type here".to_vec());
    ui.line_edit = Some(line_edit);

    let s = section(world, page, "Menus")?;
    ui.menus = Some(s);
    let bar = add(world, "menu_bar", s)?;
    for (title, items) in [
        ("Scene", ["New", "Open", "Save"]),
        ("View", ["Wireframe", "Lights", "Physics"]),
    ] {
        let menu = menu_bar_add_menu(world, bar, title)?;
        let popup = button_popup(world, menu)?;
        for item in items {
            add_item(world, popup, item, -1)?;
        }
        ui.menu_bar_menu.get_or_insert(menu);
    }
    let option_button = add(world, "option_button", s)?;
    for (id, item) in ["Small", "Medium", "Large"].into_iter().enumerate() {
        option_add_item(world, option_button, item, None, id as i64)?;
    }
    ui.option_button = Some(option_button);
    let menu_button = add_text(world, "menu_button", s, "Menu button")?;
    let popup = button_popup(world, menu_button)?;
    add_item(world, popup, "Drop a box", -1)?;
    let grid = add_check_item(world, popup, "Show grid", -1, CHECKABLE_CHECK_BOX)?;
    world.get_mut::<UiMenuItem>(grid).unwrap().checked = true;
    add_separator(world, popup, "Quality", -1)?;
    for q in ["Fast", "Fine"] {
        let r = add_check_item(world, popup, q, -1, CHECKABLE_RADIO)?;
        world.get_mut::<UiMenuItem>(r).unwrap().checked = q == "Fine";
    }
    let recent = luna_ui::spawn(world, "popup_menu", None)?;
    add_item(world, recent, "scene.json", -1)?;
    add_submenu_item(world, popup, "Recent", recent, -1)?;
    ui.menu_button = Some(menu_button);
    let color_button = add(world, "color_picker_button", s)?;
    min_size(world, color_button, [0.0, 24.0]);
    world
        .get_mut::<UiColorPickerButton>(color_button)
        .unwrap()
        .color = [0.9, 0.45, 0.2, 1.0];
    ui.color_button = Some(color_button);
    Ok(())
}

fn statics(world: &mut World, ui: &mut DemoUi, page: Entity, tex: Entity) -> Result<(), String> {
    let s = section(world, page, "Static widgets")?;
    ui.visuals = Some(s);
    let row = add(world, "hbox", s)?;
    let c = add(world, "color_rect", row)?;
    world.get_mut::<UiColorRect>(c).unwrap().color = [0.2, 0.6, 1.0, 1.0];
    let r = add(world, "reference_rect", row)?;
    *world.get_mut::<UiReferenceRect>(r).unwrap() = UiReferenceRect {
        border_color: [1.0, 0.3, 0.3, 1.0],
        border_width: 2.0,
        editor_only: false,
    };
    let p = add(world, "panel", row)?;
    add(world, "vseparator", row)?;
    let t = add(world, "texture_rect", row)?;
    *world.get_mut::<UiTextureRect>(t).unwrap() = UiTextureRect {
        texture: Some(tex),
        expand_mode: visuals::EXPAND_IGNORE_SIZE,
        stretch_mode: visuals::STRETCH_SCALE,
        ..Default::default()
    };
    let n = add(world, "nine_patch_rect", row)?;
    let nine = world.get_mut::<UiNinePatch>(n).unwrap();
    (nine.texture, nine.patch_margins) = (Some(tex), [16; 4]);
    nine.axis_stretch = [style::AXIS_TILE; 2];
    for e in [c, r, p, t] {
        min_size(world, e, [48.0, 48.0]);
    }
    min_size(world, n, [80.0, 48.0]);
    add(world, "hseparator", s)?;

    let s = section(world, page, "Labels")?;
    ui.labels = Some(s);
    let wrapped = add_text(
        world,
        "label",
        s,
        "A label wraps its words to the width it gets, with an outline and a shadow.",
    )?;
    let look = world.spawn((UiLabelSettings {
        outline_size: 3.0,
        outline_color: [0.1, 0.1, 0.3, 1.0],
        shadow_color: [0.0, 0.0, 0.0, 0.6],
        shadow_offset: [2.0, 2.0],
        font_size: 18.0,
        ..Default::default()
    },));
    let l = world.get_mut::<UiLabel>(wrapped).unwrap();
    (l.autowrap, l.settings) = (text::AUTOWRAP_WORD_SMART, Some(look));
    let cut = add_text(
        world,
        "label",
        s,
        "A label too long for its line ends in an ellipsis instead of overflowing.",
    )?;
    world.get_mut::<UiLabel>(cut).unwrap().overrun = text::OVERRUN_TRIM_ELLIPSIS;
    world.get_mut::<UiLabel>(cut).unwrap().clip_text = true;
    min_size(world, cut, [1.0, 0.0]);

    let s = section(world, page, "Containers")?;
    ui.containers = Some(s);
    let margin = add(world, "margin", s)?;
    for side in ["margin_left", "margin_top", "margin_right", "margin_bottom"] {
        style::set_override(world, margin, side, style::ThemeValue::Constant(8))?;
    }
    let boxed = add(world, "panel_container", margin)?;
    let grid = add(world, "grid", boxed)?;
    world.get_mut::<UiGrid>(grid).unwrap().columns = 3;
    for i in 0..6 {
        add_text(world, "button", grid, &format!("Grid {i}"))?;
    }
    let flow = add(world, "hflow", s)?;
    world.get_mut::<UiFlow>(flow).unwrap().alignment = 1;
    for word in ["Flow", "wraps", "its", "children", "onto", "more", "lines"] {
        add_text(world, "button", flow, word)?;
    }
    let aspect = add(world, "aspect", s)?;
    world.get_mut::<UiAspect>(aspect).unwrap().ratio = 2.0;
    min_size(world, aspect, [0.0, 60.0]);
    let wide = add(world, "color_rect", aspect)?;
    world.get_mut::<UiColorRect>(wide).unwrap().color = [0.9, 0.5, 0.2, 1.0];
    Ok(())
}

fn layout(world: &mut World, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(world, page, "Scroll container")?;
    ui.scroll = Some(s);
    let sc = add(world, "scroll_container", s)?;
    min_size(world, sc, [0.0, 110.0]);
    let inner = add(world, "vbox", sc)?;
    for i in 0..12 {
        add_text(
            world,
            "label",
            inner,
            &format!("Row {i} of a long list that scrolls"),
        )?;
    }
    set_scroll(world, sc, 1, 60)?;

    let s = section(world, page, "Split container")?;
    ui.split = Some(s);
    let split = add(world, "hsplit", s)?;
    min_size(world, split, [0.0, 80.0]);
    for side in ["Left pane", "Right pane"] {
        let p = add(world, "panel_container", split)?;
        add_text(world, "label", p, side)?;
    }
    set_split_offset(world, split, 0, 40)?;

    let s = section(world, page, "Foldable containers")?;
    ui.foldables = Some(s);
    let group = world.spawn((UiFoldableGroup::default(),));
    for (title, folded) in [("Physics", false), ("Rendering", true), ("Audio", true)] {
        let f = add_text(world, "foldable", s, title)?;
        add_text(world, "label", f, &format!("{title} settings"))?;
        set_foldable_group(world, f, Some(group))?;
        set_folded(world, f, folded)?;
    }

    let s = section(world, page, "Tab bar")?;
    ui.tab_strip = Some(s);
    let bar = add(world, "tab_bar", s)?;
    for title in ["Scene", "Physics", "Lights"] {
        add_tab(world, bar, title)?;
    }
    set_current_tab(world, bar, 1)?;
    Ok(())
}

fn lists(world: &mut World, ui: &mut DemoUi, page: Entity, tex: Entity) -> Result<(), String> {
    let s = section(world, page, "Item list")?;
    let item_list = add(world, "item_list", s)?;
    min_size(world, item_list, [0.0, 120.0]);
    let mut items = vec![];
    for item in ["Sphere", "Box", "Capsule", "Cloth", "Hair"] {
        let it = add_text(world, "list_item", item_list, item)?;
        world.get_mut::<UiListItem>(it).unwrap().icon = Some(tex);
        world.get_mut::<UiListItem>(it).unwrap().icon_region = [0.0, 0.0, 16.0, 16.0];
        items.push(it);
    }
    select_item(world, item_list, items[1], true)?;
    ui.item_list = Some(item_list);

    let s = section(world, page, "Tree")?;
    let tree = add(world, "tree", s)?;
    min_size(world, tree, [0.0, 250.0]);
    set_tree_columns(world, tree, 2)?;
    world.get_mut::<UiTree>(tree).unwrap().column_titles_visible = true;
    set_column_title(world, tree, 0, "Node")?;
    set_column_title(world, tree, 1, "Visible")?;
    // Every name can be renamed in place.
    let item = |world: &mut World, parent: Option<Entity>, name: &str| -> Result<Entity, String> {
        let it = create_tree_item(world, tree, parent, -1)?;
        set_item_text(world, it, 0, name)?;
        let mut cell = item_cell(world, it, 0)?;
        cell.editable = true;
        set_item_cell(world, it, 0, cell)?;
        Ok(it)
    };
    let scene = item(world, None, "Scene")?;
    for (group, kids) in [
        ("Bodies", ["Ground", "Pyramid"]),
        ("Lights", ["Sun", "Lamps"]),
    ] {
        let g = item(world, Some(scene), group)?;
        for k in kids {
            let c = item(world, Some(g), k)?;
            set_cell_mode(world, c, 1, CELL_MODE_CHECK)?;
            set_item_checked(world, c, 1, k != "Lamps")?;
            if k == "Sun" {
                set_selected_cell(world, c, 0)?;
            }
        }
    }
    ui.tree = Some(tree);
    Ok(())
}

fn texts(world: &mut World, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(world, page, "Rich text")?;
    let rich_text = add(world, "rich_text_label", s)?;
    world.get_mut::<UiRichText>(rich_text).unwrap().bbcode = true;
    min_size(world, rich_text, [0.0, 120.0]);
    let bbcode = format!(
        "[b]luna[/b] draws its own [color=#7fd4ff]rich text[/color]: \
         [img width=32]{PICTURE}[/img] a picture and [font={FONT}]an imported font[/font]."
    );
    text::set_text(world, rich_text, &bbcode);
    ui.rich_text = Some(rich_text);
    let table = add(world, "rich_text_label", s)?;
    world.get_mut::<UiRichText>(table).unwrap().bbcode = true;
    min_size(world, table, [0.0, 110.0]);
    text::set_text(
        world,
        table,
        "[table=2][cell bg=#334466 border=#8888ff]Body[/cell][cell bg=#334466 border=#8888ff]Mass[/cell]\
         [cell]Sphere[/cell][cell]1.0[/cell][cell]Box[/cell][cell]2.5[/cell][/table]\n\
         [wave amp=40 freq=4]waving[/wave] [rainbow]rainbow[/rainbow] [u]underlined[/u] [s]struck[/s]",
    );
    ui.rich_table = Some(table);

    let s = section(world, page, "Text edit")?;
    let text_edit_e = add(world, "text_edit", s)?;
    min_size(world, text_edit_e, [0.0, 90.0]);
    text_edit(world, text_edit_e, |t| {
        t.set_text("A text edit with a selection\nand carets on\nseveral lines.");
        t.select((0, 2), (0, 11), 0);
        t.add_caret(1, 4);
        t.add_caret(2, 7);
    });
    world
        .get_mut::<UiTextEdit>(text_edit_e)
        .unwrap()
        .caret_force_displayed = true;
    ui.text_edit = Some(text_edit_e);

    let s = section(world, page, "Code edit")?;
    let code = add(world, "code_edit", s)?;
    min_size(world, code, [0.0, 130.0]);
    world.insert(
        code,
        (UiCodeHighlighter {
            number_color: [0.63, 1.0, 0.88, 1.0],
            symbol_color: [0.67, 0.79, 1.0, 1.0],
            function_color: [0.34, 0.7, 1.0, 1.0],
            member_variable_color: [0.74, 0.88, 1.0, 1.0],
            uint_suffix: false,
        },),
    );
    let rules = world.register_blob(HIGHLIGHT_RULES_BLOB);
    let keywords = "keyword 1 0.44 0.52 1 fn let mut for in if else return\n\
                    region 0.8 0.81 0.82 0.5 //";
    world.set_blob(code, rules, keywords.as_bytes().to_vec());
    text_edit(world, code, |t| {
        t.set_text(
            "// Spin every body a little.\nfn spin(bodies: &mut [Body]) {\n    \
             for b in bodies {\n        b.turn(0.25);\n    }\n}",
        )
    });
    ui.code_edit = Some(code);
    Ok(())
}

fn graph(world: &mut World, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let graph = add(world, "graph_edit", page)?;
    min_size(world, graph, [SECTION, 320.0]);
    fill(world, graph, 0)?;
    world.get_mut::<UiGraphEdit>(graph).unwrap().show_menu = false;
    let mut nodes = vec![];
    for (i, title) in ["Input", "Mix", "Output"].into_iter().enumerate() {
        let n = add_text(world, "graph_node", graph, title)?;
        world.get_mut::<UiGraphElement>(n).unwrap().position_offset =
            [30.0 + 150.0 * i as f32, 60.0 + 50.0 * (i % 2) as f32];
        add_text(world, "label", n, &format!("{title} port"))?;
        let slot = GraphSlot {
            enable_left: i > 0,
            enable_right: i < 2,
            ..GraphSlot::default()
        };
        set_graph_slot(world, n, 0, slot)?;
        nodes.push(n);
    }
    connect_graph_nodes(world, graph, nodes[0], 0, nodes[1], 0, false)?;
    connect_graph_nodes(world, graph, nodes[1], 0, nodes[2], 0, false)?;
    let frame = add_text(world, "graph_frame", graph, "Sources")?;
    attach_graph_element_to_frame(world, nodes[0], frame)?;
    set_graph_element_selected(world, nodes[1], true)?;
    ui.graph = Some(graph);
    Ok(())
}

fn views(world: &mut World, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(world, page, "Sub-viewport: a second camera")?;
    let target = world.spawn((GpuTexture {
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
    world.spawn((pose, camera));
    let host = add(world, "sub_viewport_container", s)?;
    let h = world.get_mut::<UiSubViewportHost>(host).unwrap();
    (h.root, h.stretch) = (Some(target), true);
    min_size(world, host, [SECTION, 168.0]);
    ui.sub_viewport = Some(host);

    let s = section(world, page, "Video player")?;
    let stream = world.spawn((UiVideoStream::default(),));
    let ogg = world.register_blob(luna::luna_video::OGG_BLOB);
    world.set_blob(stream, ogg, CLIP.to_vec());
    let video = add(world, "video_player", s)?;
    let v = world.get_mut::<UiVideo>(video).unwrap();
    (v.stream, v.playing, v.looping, v.expand) = (Some(stream), true, true, true);
    min_size(world, video, [240.0, 136.0]);
    ui.video = Some(video);

    let s = section(world, page, "Virtual joystick")?;
    let joystick = add(world, "virtual_joystick", s)?;
    min_size(world, joystick, [150.0, 150.0]);
    ui.joystick = Some(joystick);
    Ok(())
}
