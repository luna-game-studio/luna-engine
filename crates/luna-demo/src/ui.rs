//! `demo.ui`: a panel at the right of the screen showing the UI widgets in tabs (controls,
//! lists, text, graph), with a slot left for the code editor. It is World data an agent drives
//! like any UI: the `demo.ui` singleton's `DemoUi` names the widgets, `ui.input.click` and
//! `platform.input.simulate` drive them, `ui.event.read` reports what they did.

use luna::luna_ui::text::{self, UiLabel};
use luna::luna_ui::widgets::menu_button::option_add_item;
use luna::luna_ui::widgets::range::UiRange;
use luna::luna_ui::{
    self, GraphSlot, NAME_BLOB, SIZE_EXPAND, SIZE_FILL, UiGraphEdit, UiGraphElement, UiPlace,
    UiRichText, connect_graph_nodes, create_tree_item, screen_root, set_graph_slot, set_item_text,
    set_size_flags,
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

component! {
    /// The widgets of the demo's UI panel, on the `demo.ui` singleton: the panel and its tabs,
    /// and a widget of each kind an agent drives.
    #[derive(Default)]
    pub struct DemoUi {
        pub panel: Option<Entity>,
        pub tabs: Option<Entity>,
        pub button: Option<Entity>,
        pub check_box: Option<Entity>,
        pub option_button: Option<Entity>,
        pub slider: Option<Entity>,
        pub progress: Option<Entity>,
        pub spin_box: Option<Entity>,
        pub line_edit: Option<Entity>,
        pub color_button: Option<Entity>,
        pub item_list: Option<Entity>,
        pub tree: Option<Entity>,
        pub rich_text: Option<Entity>,
        pub text_edit: Option<Entity>,
        pub code_slot: Option<Entity>,
        pub graph: Option<Entity>,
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
            "crates/luna-demo/docs/ui.toml",
            include_str!("../docs/ui.toml"),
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

/// A tab page of `tabs` named `name`: a vertical box.
fn page(world: &mut World, tabs: Entity, name: &str) -> Result<Entity, String> {
    let p = add(world, "vbox", tabs)?;
    let blob = world.register_blob(NAME_BLOB);
    world.set_blob(p, blob, name.as_bytes().to_vec());
    Ok(p)
}

fn min_height(world: &mut World, e: Entity, h: f32) {
    if let Some(p) = world.get_mut::<UiPlace>(e) {
        p.min_size[1] = h;
    }
}

/// Builds the panel on the screen root.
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
    set_size_flags(world, tabs, 1, SIZE_FILL | SIZE_EXPAND)?;

    let controls = page(world, tabs, "Controls")?;
    let button = add_text(world, "button", controls, "Press me")?;
    let check_box = add_text(world, "check_box", controls, "Check box")?;
    add_text(world, "check_button", controls, "Check button")?;
    let option_button = add(world, "option_button", controls)?;
    for (id, item) in ["Small", "Medium", "Large"].into_iter().enumerate() {
        option_add_item(world, option_button, item, None, id as i64)?;
    }
    add_text(world, "link_button", controls, "A link button")?;
    let slider = add(world, "hslider", controls)?;
    world.get_mut::<UiRange>(slider).unwrap().value = 40.0;
    let progress = add(world, "progress_bar", controls)?;
    world.get_mut::<UiRange>(progress).unwrap().share = Some(slider);
    let spin_box = add(world, "spin_box", controls)?;
    let line_edit = add(world, "line_edit", controls)?;
    let placeholder = world.register_blob(luna_ui::widgets::line_edit::PLACEHOLDER_BLOB);
    world.set_blob(line_edit, placeholder, b"Type here".to_vec());
    let color_button = add(world, "color_picker_button", controls)?;
    min_height(world, color_button, 24.0);
    add(world, "hseparator", controls)?;

    let lists = page(world, tabs, "Lists")?;
    let item_list = add(world, "item_list", lists)?;
    min_height(world, item_list, 120.0);
    for item in ["Sphere", "Box", "Capsule", "Cloth", "Hair"] {
        add_text(world, "list_item", item_list, item)?;
    }
    let tree = add(world, "tree", lists)?;
    set_size_flags(world, tree, 1, SIZE_FILL | SIZE_EXPAND)?;
    let scene = create_tree_item(world, tree, None, -1)?;
    set_item_text(world, scene, 0, "Scene")?;
    for (group, kids) in [
        ("Bodies", ["Ground", "Pyramid"]),
        ("Lights", ["Sun", "Lamps"]),
    ] {
        let g = create_tree_item(world, tree, Some(scene), -1)?;
        set_item_text(world, g, 0, group)?;
        for k in kids {
            let c = create_tree_item(world, tree, Some(g), -1)?;
            set_item_text(world, c, 0, k)?;
        }
    }

    let texts = page(world, tabs, "Text")?;
    let rich_text = add(world, "rich_text_label", texts)?;
    world.get_mut::<UiRichText>(rich_text).unwrap().bbcode = true;
    min_height(world, rich_text, 140.0);
    let bbcode = format!(
        "[b]luna[/b] draws its own [color=#7fd4ff]rich text[/color]: \
         [img width=32]{PICTURE}[/img] a picture and [font={FONT}]an imported font[/font]."
    );
    text::set_text(world, rich_text, &bbcode);
    let text_edit = add_text(world, "text_edit", texts, "A text edit.\nTwo lines.")?;
    min_height(world, text_edit, 80.0);
    // The code editor is not built yet; this slot shows where it goes.
    let code_slot = add(world, "panel_container", texts)?;
    set_size_flags(world, code_slot, 1, SIZE_FILL | SIZE_EXPAND)?;
    let note = add_text(world, "label", code_slot, "Code editor: coming")?;
    world.get_mut::<UiLabel>(note).unwrap().h_align = text::ALIGN_H_CENTER;

    let graphs = page(world, tabs, "Graph")?;
    let graph = add(world, "graph_edit", graphs)?;
    set_size_flags(world, graph, 1, SIZE_FILL | SIZE_EXPAND)?;
    world.get_mut::<UiGraphEdit>(graph).unwrap().show_menu = false;
    let mut nodes = vec![];
    for (i, title) in ["Input", "Output"].into_iter().enumerate() {
        let n = add(world, "graph_node", graph)?;
        world.get_mut::<UiGraphElement>(n).unwrap().position_offset =
            [20.0 + 150.0 * i as f32, 40.0];
        add_text(world, "label", n, title)?;
        let slot = GraphSlot {
            enable_left: i == 1,
            enable_right: i == 0,
            ..GraphSlot::default()
        };
        set_graph_slot(world, n, 0, slot)?;
        nodes.push(n);
    }
    connect_graph_nodes(world, graph, nodes[0], 0, nodes[1], 0, false)?;

    Ok(DemoUi {
        panel: Some(panel),
        tabs: Some(tabs),
        button: Some(button),
        check_box: Some(check_box),
        option_button: Some(option_button),
        slider: Some(slider),
        progress: Some(progress),
        spin_box: Some(spin_box),
        line_edit: Some(line_edit),
        color_button: Some(color_button),
        item_list: Some(item_list),
        tree: Some(tree),
        rich_text: Some(rich_text),
        text_edit: Some(text_edit),
        code_slot: Some(code_slot),
        graph: Some(graph),
    })
}
