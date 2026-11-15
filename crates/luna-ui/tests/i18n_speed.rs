//! The frames that switch the language of a panel built as the demo's, every text bound to a
//! message, drawn by the null renderer with a Chinese font for Han, and with fonts named for
//! Chinese and for English, which every switch reorders. Gated in release builds:
//! `cargo test --release -p luna-ui --test i18n_speed -- --ignored --nocapture --test-threads=1`.

use std::time::Instant;

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};
use luna_ecs::{Entity, Registry};
use luna_i18n::{I18nModule, Text, args, msg};
use luna_renderer::{Backend, GpuTexture, RendererConfig, RendererModule, Target};
use luna_ui::testing::UiTestApp;
use luna_ui::text::{UiFont, UiLabel, UiLabelSettings};
use luna_ui::widgets::button::{UiButtonGroup, UiPressable, UiTextureButton, set_pressed};
use luna_ui::widgets::color_picker::{UiColorPicker, UiColorPickerButton};
use luna_ui::widgets::menu::{
    CHECKABLE_CHECK_BOX, CHECKABLE_RADIO, UiMenuItem, add_check_item, add_item, add_separator,
    add_submenu_item,
};
use luna_ui::widgets::menu_button::{button_popup, menu_bar_add_menu, option_add_item};
use luna_ui::widgets::range::{FILL_CLOCKWISE, UiProgress, UiRange, UiTextureProgress};
use luna_ui::widgets::visuals;
use luna_ui::*;

/// Twice the medians on the Intel Core i5-14490F (9.2 ms and 5.3 ms, load average 1.5): the
/// first switch rasterizes the new glyphs, the later ones find them.
const FIRST_GATE_MS: f64 = 18.4;
const LATER_GATE_MS: f64 = 10.7;
/// With the language fonts reordered on every switch: twice the highest median on the same
/// machine (13.8 ms, load average 2.9 to 4.0) for the first switch; the later ones' twice
/// (2 × 7.96 ms) passes the 14.2 ms ceiling, so the ceiling.
const REORDER_FIRST_GATE_MS: f64 = 27.6;
const REORDER_LATER_GATE_MS: f64 = 14.2;
/// The Chinese face: Noto Sans CJK SC, face 2 of the system's collection.
const CJK: &str = "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc";

/// Every message the panel shows: its id under `demo.`, English, Chinese.
const MESSAGES: &[(&str, &str, &str)] = &[
    ("title", "luna UI", "luna 界面"),
    ("controls", "Controls", "控件"),
    ("static", "Static", "静态"),
    ("layout", "Layout", "布局"),
    ("lists", "Lists", "列表"),
    ("text", "Text", "文本"),
    ("graph", "Graph", "节点图"),
    ("views", "Views", "视图"),
    ("colour", "Colour", "颜色"),
    (
        "drop",
        "Drop 20 more spheres into the scene?",
        "再向场景投放 20 个球体？",
    ),
    ("buttons", "Buttons", "按钮"),
    ("press", "Press me", "按我"),
    ("check_box", "Check box", "复选框"),
    ("check_button", "Check button", "勾选按钮"),
    ("link", "A link button", "一个链接按钮"),
    ("low", "Low", "低"),
    ("mid", "Mid", "中"),
    ("high", "High", "高"),
    ("ranges", "Ranges", "范围"),
    ("fields", "Text fields", "文本框"),
    ("type_here", "Type here", "在此输入"),
    ("menus", "Menus", "菜单"),
    ("scene", "Scene", "场景"),
    ("new", "New", "新建"),
    ("open", "Open", "打开"),
    ("save", "Save", "保存"),
    ("view", "View", "查看"),
    ("wireframe", "Wireframe", "线框"),
    ("lights", "Lights", "灯光"),
    ("physics", "Physics", "物理"),
    ("small", "Small", "小"),
    ("medium", "Medium", "中等"),
    ("large", "Large", "大"),
    ("menu_button", "Menu button", "菜单按钮"),
    ("drop_box", "Drop a box", "投放一个箱子"),
    ("show_grid", "Show grid", "显示网格"),
    ("quality", "Quality", "质量"),
    ("fast", "Fast", "快速"),
    ("fine", "Fine", "精细"),
    ("recent", "Recent", "最近"),
    ("statics", "Static widgets", "静态控件"),
    ("labels", "Labels", "标签"),
    (
        "wrapped",
        "A label wraps its words to the width it gets, with an outline and a shadow.",
        "标签按它得到的宽度换行，带有描边和阴影。",
    ),
    (
        "cut",
        "A label too long for its line ends in an ellipsis instead of overflowing.",
        "一行放不下的标签以省略号结尾，而不会溢出。",
    ),
    ("containers", "Containers", "容器"),
    ("grid", "Grid {index}", "网格 {index}"),
    ("flow_0", "Flow", "流式"),
    ("flow_1", "wraps", "布局"),
    ("flow_2", "its", "把"),
    ("flow_3", "children", "子节点"),
    ("flow_4", "onto", "排到"),
    ("flow_5", "more", "更多"),
    ("flow_6", "lines", "行"),
    ("scroll", "Scroll container", "滚动容器"),
    (
        "row",
        "Row {index} of a long list that scrolls",
        "可滚动长列表的第 {index} 行",
    ),
    ("split", "Split container", "分割容器"),
    ("left", "Left pane", "左窗格"),
    ("right", "Right pane", "右窗格"),
    ("foldables", "Foldable containers", "可折叠容器"),
    ("rendering", "Rendering", "渲染"),
    ("audio", "Audio", "音频"),
    ("settings", "{title} settings", "{title}设置"),
    ("tab_bar", "Tab bar", "标签栏"),
    ("item_list", "Item list", "项目列表"),
    ("sphere", "Sphere", "球体"),
    ("box", "Box", "箱子"),
    ("capsule", "Capsule", "胶囊"),
    ("cloth", "Cloth", "布料"),
    ("hair", "Hair", "毛发"),
    ("tree", "Tree", "树"),
    ("node", "Node", "节点"),
    ("visible", "Visible", "可见"),
    ("bodies", "Bodies", "物体"),
    ("ground", "Ground", "地面"),
    ("pyramid", "Pyramid", "金字塔"),
    ("sun", "Sun", "太阳"),
    ("lamps", "Lamps", "灯"),
    ("rich", "Rich text", "富文本"),
    (
        "rich_body",
        "[b]luna[/b] draws its own [color=#7fd4ff]rich text[/color]: [img width=32]checker.png[/img] \
         a picture and [font=fonts/Inter_Regular.woff2]an imported font[/font].",
        "[b]luna[/b] 自己绘制[color=#7fd4ff]富文本[/color]：[img width=32]checker.png[/img]\
         一张图片和[font=fonts/Inter_Regular.woff2]一种导入的字体[/font]。",
    ),
    (
        "rich_table",
        "[table=2][cell bg=#334466 border=#8888ff]Body[/cell][cell bg=#334466 border=#8888ff]Mass\
         [/cell][cell]Sphere[/cell][cell]1.0[/cell][cell]Box[/cell][cell]2.5[/cell][/table]\n\
         [wave amp=40 freq=4]waving[/wave] [rainbow]rainbow[/rainbow] [u]underlined[/u] \
         [s]struck[/s]",
        "[table=2][cell bg=#334466 border=#8888ff]物体[/cell][cell bg=#334466 border=#8888ff]质量\
         [/cell][cell]球体[/cell][cell]1.0[/cell][cell]箱子[/cell][cell]2.5[/cell][/table]\n\
         [wave amp=40 freq=4]波动[/wave] [rainbow]彩虹[/rainbow] [u]下划线[/u] [s]删除线[/s]",
    ),
    ("text_edit", "Text edit", "文本编辑"),
    ("code_edit", "Code edit", "代码编辑"),
    ("input", "Input", "输入"),
    ("mix", "Mix", "混合"),
    ("output", "Output", "输出"),
    ("port", "{title} port", "{title}端口"),
    ("sources", "Sources", "来源"),
    (
        "sub_viewport",
        "Sub-viewport: a second camera",
        "子视口：第二台摄像机",
    ),
    ("video", "Video player", "视频播放器"),
    ("joystick", "Virtual joystick", "虚拟摇杆"),
];

/// Message `demo.<id>`.
fn t(id: &str) -> Text {
    msg(format!("demo.{id}")).into()
}

/// The table of `MESSAGES` in column `c` (1 English, 2 Chinese), as JSON.
fn table(c: usize) -> &'static str {
    let messages: serde_json::Map<String, serde_json::Value> = MESSAGES
        .iter()
        .map(|m| {
            let text = [m.1, m.2][c - 1];
            (m.0.to_string(), serde_json::json!({ "text": text }))
        })
        .collect();
    let json = serde_json::json!({ "demo": messages }).to_string();
    Box::leak(json.into_boxed_str())
}

/// The module `demo`, holding the panel's tables.
struct Demo;

impl Module for Demo {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("demo", "1.0.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<StringsFile> {
        vec![
            StringsFile::Embedded("strings/en.strings.json", table(1)),
            StringsFile::Embedded("strings/zh-Hans.strings.json", table(2)),
        ]
    }
}

// The demo's panel (`examples/demo/src/ui.rs`) with every text a message, less the second
// camera, which the null renderer would not draw.

const WIDTH: f32 = 340.0;
const MARGIN: f32 = 8.0;
const SECTION: f32 = 300.0;

fn add(registry: &mut Registry, kind: &str, parent: Entity) -> Entity {
    spawn(registry, kind, Some(parent)).unwrap()
}

fn add_text(registry: &mut Registry, kind: &str, parent: Entity, s: Text) -> Entity {
    let e = add(registry, kind, parent);
    text::set_text(registry, e, s);
    e
}

fn min_size(registry: &mut Registry, e: Entity, size: [f32; 2]) {
    registry.get_mut::<UiPlace>(e).unwrap().min_size = size;
}

fn fill(registry: &mut Registry, e: Entity, axis: usize) {
    set_size_flags(registry, e, axis, SIZE_FILL | SIZE_EXPAND).unwrap();
}

/// A tab page titled by message `name`.
fn page(registry: &mut Registry, tabs: Entity, name: &str) -> Entity {
    let p = add_text(registry, "scroll_container", tabs, t(name));
    registry.get_mut::<UiScroll>(p).unwrap().horizontal_mode = SCROLL_MODE_DISABLED;
    let flow = add(registry, "hflow", p);
    fill(registry, flow, 0);
    flow
}

fn section(registry: &mut Registry, page: Entity, title: &str) -> Entity {
    let s = add(registry, "vbox", page);
    min_size(registry, s, [SECTION, 0.0]);
    fill(registry, s, 0);
    add_text(registry, "label", s, t(title));
    s
}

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

/// Builds the panel on the screen root and the hidden dialogs; returns the `Press me` button.
fn panel(registry: &mut Registry) -> Entity {
    let root = screen_root(registry).unwrap();
    let panel = add(registry, "panel_container", root);
    let place = registry.get_mut::<UiPlace>(panel).unwrap();
    place.anchors = [1.0, 0.0, 1.0, 1.0];
    place.offsets = [-WIDTH - MARGIN, MARGIN, -MARGIN, -MARGIN];
    let body = add(registry, "vbox", panel);
    add_text(registry, "label", body, t("title"));
    let tabs = add(registry, "tab_container", body);
    fill(registry, tabs, 1);
    let tex = checker(registry, 64, 8, [200, 200, 210, 255], [70, 80, 100, 255]);

    let p = page(registry, tabs, "controls");
    let press = controls(registry, p, tex);
    let p = page(registry, tabs, "static");
    statics(registry, p, tex);
    let p = page(registry, tabs, "layout");
    layout(registry, p);
    let p = page(registry, tabs, "lists");
    lists(registry, p, tex);
    let p = page(registry, tabs, "text");
    texts(registry, p);
    let p = page(registry, tabs, "graph");
    graph(registry, p);
    let p = page(registry, tabs, "views");
    views(registry, p);
    let colour = page(registry, tabs, "colour");
    let picker = add(registry, "color_picker", colour);
    registry.get_mut::<UiColorPicker>(picker).unwrap().color = [0.25, 0.6, 0.95, 1.0];

    let dialog = spawn(registry, "confirmation_dialog", None).unwrap();
    text::set_text(registry, dialog, t("drop"));
    let files = spawn(registry, "file_dialog", None).unwrap();
    registry.get_mut::<UiFileDialog>(files).unwrap().file_mode = FILE_MODE_OPEN_FILE;
    press
}

fn controls(registry: &mut Registry, page: Entity, tex: Entity) -> Entity {
    let s = section(registry, page, "buttons");
    let press = add_text(registry, "button", s, t("press"));
    add_text(registry, "check_box", s, t("check_box"));
    let on = add_text(registry, "check_button", s, t("check_button"));
    set_pressed(registry, on, true);
    add_text(registry, "link_button", s, t("link"));
    let row = add(registry, "hbox", s);
    let group = registry.spawn((UiButtonGroup::default(),));
    for (i, name) in ["low", "mid", "high"].into_iter().enumerate() {
        let r = add_text(registry, "check_box", row, t(name));
        registry.get_mut::<UiPressable>(r).unwrap().group = Some(group);
        if i == 1 {
            set_pressed(registry, r, true);
        }
    }
    let pressed = checker(registry, 32, 4, [255, 200, 80, 255], [120, 80, 20, 255]);
    let tb = add(registry, "texture_button", row);
    let b = registry.get_mut::<UiTextureButton>(tb).unwrap();
    (b.normal, b.hover, b.pressed) = (Some(tex), Some(pressed), Some(pressed));
    min_size(registry, tb, [32.0, 32.0]);

    let s = section(registry, page, "ranges");
    let slider = add(registry, "hslider", s);
    registry.get_mut::<UiRange>(slider).unwrap().value = 40.0;
    let progress = add(registry, "progress_bar", s);
    registry.get_mut::<UiRange>(progress).unwrap().share = Some(slider);
    let waiting = add(registry, "progress_bar", s);
    registry
        .get_mut::<UiProgress>(waiting)
        .unwrap()
        .indeterminate = true;
    let bar = add(registry, "hscroll_bar", s);
    let r = registry.get_mut::<UiRange>(bar).unwrap();
    (r.page, r.value) = (25.0, 30.0);
    let row = add(registry, "hbox", s);
    let v = add(registry, "vslider", row);
    registry.get_mut::<UiRange>(v).unwrap().value = 70.0;
    min_size(registry, v, [0.0, 96.0]);
    let vb = add(registry, "vscroll_bar", row);
    registry.get_mut::<UiRange>(vb).unwrap().page = 40.0;
    let ring = add(registry, "texture_progress_bar", row);
    let fg = checker(registry, 64, 2, [90, 200, 120, 255], [40, 150, 90, 255]);
    let tp = registry.get_mut::<UiTextureProgress>(ring).unwrap();
    (tp.under, tp.progress, tp.fill_mode) = (Some(tex), Some(fg), FILL_CLOCKWISE);
    registry.get_mut::<UiRange>(ring).unwrap().value = 65.0;

    let s = section(registry, page, "fields");
    add(registry, "spin_box", s);
    let line_edit = add(registry, "line_edit", s);
    text::set_text(registry, line_edit, t("type_here"));

    let s = section(registry, page, "menus");
    let bar = add(registry, "menu_bar", s);
    for (title, items) in [
        ("scene", ["new", "open", "save"]),
        ("view", ["wireframe", "lights", "physics"]),
    ] {
        let menu = menu_bar_add_menu(registry, bar, t(title)).unwrap();
        let popup = button_popup(registry, menu).unwrap();
        for item in items {
            add_item(registry, popup, t(item), -1).unwrap();
        }
    }
    let option_button = add(registry, "option_button", s);
    for (id, item) in ["small", "medium", "large"].into_iter().enumerate() {
        option_add_item(registry, option_button, t(item), None, id as i64).unwrap();
    }
    let menu_button = add_text(registry, "menu_button", s, t("menu_button"));
    let popup = button_popup(registry, menu_button).unwrap();
    add_item(registry, popup, t("drop_box"), -1).unwrap();
    let grid = add_check_item(registry, popup, t("show_grid"), -1, CHECKABLE_CHECK_BOX).unwrap();
    registry.get_mut::<UiMenuItem>(grid).unwrap().checked = true;
    add_separator(registry, popup, t("quality"), -1).unwrap();
    for q in ["fast", "fine"] {
        let r = add_check_item(registry, popup, t(q), -1, CHECKABLE_RADIO).unwrap();
        registry.get_mut::<UiMenuItem>(r).unwrap().checked = q == "fine";
    }
    let recent = spawn(registry, "popup_menu", None).unwrap();
    add_item(registry, recent, "scene.json", -1).unwrap();
    add_submenu_item(registry, popup, t("recent"), recent, -1).unwrap();
    let color_button = add(registry, "color_picker_button", s);
    min_size(registry, color_button, [0.0, 24.0]);
    let c = registry
        .get_mut::<UiColorPickerButton>(color_button)
        .unwrap();
    c.color = [0.9, 0.45, 0.2, 1.0];
    press
}

fn statics(registry: &mut Registry, page: Entity, tex: Entity) {
    let s = section(registry, page, "statics");
    let row = add(registry, "hbox", s);
    let c = add(registry, "color_rect", row);
    registry.get_mut::<UiColorRect>(c).unwrap().color = [0.2, 0.6, 1.0, 1.0];
    let r = add(registry, "reference_rect", row);
    *registry.get_mut::<UiReferenceRect>(r).unwrap() = UiReferenceRect {
        border_color: [1.0, 0.3, 0.3, 1.0],
        border_width: 2.0,
        editor_only: false,
    };
    let p = add(registry, "panel", row);
    add(registry, "vseparator", row);
    let tr = add(registry, "texture_rect", row);
    *registry.get_mut::<UiTextureRect>(tr).unwrap() = UiTextureRect {
        texture: Some(tex),
        expand_mode: visuals::EXPAND_IGNORE_SIZE,
        stretch_mode: visuals::STRETCH_SCALE,
        ..Default::default()
    };
    let n = add(registry, "nine_patch_rect", row);
    let nine = registry.get_mut::<UiNinePatch>(n).unwrap();
    (nine.texture, nine.patch_margins) = (Some(tex), [16; 4]);
    nine.axis_stretch = [style::AXIS_TILE; 2];
    for e in [c, r, p, tr] {
        min_size(registry, e, [48.0, 48.0]);
    }
    min_size(registry, n, [80.0, 48.0]);
    add(registry, "hseparator", s);

    let s = section(registry, page, "labels");
    let wrapped = add_text(registry, "label", s, t("wrapped"));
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
    let cut = add_text(registry, "label", s, t("cut"));
    let l = registry.get_mut::<UiLabel>(cut).unwrap();
    (l.overrun, l.clip_text) = (text::OVERRUN_TRIM_ELLIPSIS, true);
    min_size(registry, cut, [1.0, 0.0]);

    let s = section(registry, page, "containers");
    let margin = add(registry, "margin", s);
    for side in ["margin_left", "margin_top", "margin_right", "margin_bottom"] {
        style::set_override(registry, margin, side, style::ThemeValue::Constant(8)).unwrap();
    }
    let boxed = add(registry, "panel_container", margin);
    let grid = add(registry, "grid", boxed);
    registry.get_mut::<UiGrid>(grid).unwrap().columns = 3;
    for i in 0..6 {
        let grid_i = msg("demo.grid").with(args! { index: i });
        add_text(registry, "button", grid, grid_i.into());
    }
    let flow = add(registry, "hflow", s);
    registry.get_mut::<UiFlow>(flow).unwrap().alignment = 1;
    for i in 0..7 {
        add_text(registry, "button", flow, t(&format!("flow_{i}")));
    }
    let aspect = add(registry, "aspect", s);
    registry.get_mut::<UiAspect>(aspect).unwrap().ratio = 2.0;
    min_size(registry, aspect, [0.0, 60.0]);
    let wide = add(registry, "color_rect", aspect);
    registry.get_mut::<UiColorRect>(wide).unwrap().color = [0.9, 0.5, 0.2, 1.0];
}

fn layout(registry: &mut Registry, page: Entity) {
    let s = section(registry, page, "scroll");
    let sc = add(registry, "scroll_container", s);
    min_size(registry, sc, [0.0, 110.0]);
    let inner = add(registry, "vbox", sc);
    for i in 0..12 {
        let row = msg("demo.row").with(args! { index: i });
        add_text(registry, "label", inner, row.into());
    }
    set_scroll(registry, sc, 1, 60).unwrap();

    let s = section(registry, page, "split");
    let split = add(registry, "hsplit", s);
    min_size(registry, split, [0.0, 80.0]);
    for side in ["left", "right"] {
        let p = add(registry, "panel_container", split);
        add_text(registry, "label", p, t(side));
    }
    set_split_offset(registry, split, 0, 40).unwrap();

    let s = section(registry, page, "foldables");
    let group = registry.spawn((UiFoldableGroup::default(),));
    for (title, folded) in [("physics", false), ("rendering", true), ("audio", true)] {
        let f = add_text(registry, "foldable", s, t(title));
        let settings = msg("demo.settings").with(args! { title: msg(format!("demo.{title}")) });
        add_text(registry, "label", f, settings.into());
        set_foldable_group(registry, f, Some(group)).unwrap();
        set_folded(registry, f, folded).unwrap();
    }

    let s = section(registry, page, "tab_bar");
    let bar = add(registry, "tab_bar", s);
    for title in ["scene", "physics", "lights"] {
        add_tab(registry, bar, t(title)).unwrap();
    }
    set_current_tab(registry, bar, 1).unwrap();
}

fn lists(registry: &mut Registry, page: Entity, tex: Entity) {
    let s = section(registry, page, "item_list");
    let item_list = add(registry, "item_list", s);
    min_size(registry, item_list, [0.0, 120.0]);
    let mut items = vec![];
    for item in ["sphere", "box", "capsule", "cloth", "hair"] {
        let it = add_text(registry, "list_item", item_list, t(item));
        let li = registry.get_mut::<UiListItem>(it).unwrap();
        (li.icon, li.icon_region) = (Some(tex), [0.0, 0.0, 16.0, 16.0]);
        items.push(it);
    }
    select_item(registry, item_list, items[1], true).unwrap();

    let s = section(registry, page, "tree");
    let tree = add(registry, "tree", s);
    min_size(registry, tree, [0.0, 250.0]);
    set_tree_columns(registry, tree, 2).unwrap();
    registry
        .get_mut::<UiTree>(tree)
        .unwrap()
        .column_titles_visible = true;
    set_column_title(registry, tree, 0, t("node")).unwrap();
    set_column_title(registry, tree, 1, t("visible")).unwrap();
    let item = |registry: &mut Registry, parent: Option<Entity>, name: &str| {
        let it = create_tree_item(registry, tree, parent, -1).unwrap();
        set_item_text(registry, it, 0, t(name)).unwrap();
        let mut cell = item_cell(registry, it, 0).unwrap();
        cell.editable = true;
        set_item_cell(registry, it, 0, cell).unwrap();
        it
    };
    let scene = item(registry, None, "scene");
    for (group, kids) in [
        ("bodies", ["ground", "pyramid"]),
        ("lights", ["sun", "lamps"]),
    ] {
        let g = item(registry, Some(scene), group);
        for k in kids {
            let c = item(registry, Some(g), k);
            set_cell_mode(registry, c, 1, CELL_MODE_CHECK).unwrap();
            set_item_checked(registry, c, 1, k != "lamps").unwrap();
            if k == "sun" {
                set_selected_cell(registry, c, 0).unwrap();
            }
        }
    }
}

fn texts(registry: &mut Registry, page: Entity) {
    let s = section(registry, page, "rich");
    for (id, height) in [("rich_body", 120.0), ("rich_table", 110.0)] {
        let rich = add(registry, "rich_text_label", s);
        registry.get_mut::<UiRichText>(rich).unwrap().bbcode = true;
        min_size(registry, rich, [0.0, height]);
        text::set_text(registry, rich, t(id));
    }

    let s = section(registry, page, "text_edit");
    let edit = add(registry, "text_edit", s);
    min_size(registry, edit, [0.0, 90.0]);
    text_edit(registry, edit, |t| {
        t.set_text("A text edit with a selection\nand carets on\nseveral lines.");
        t.select((0, 2), (0, 11), 0);
        t.add_caret(1, 4);
        t.add_caret(2, 7);
    });
    registry
        .get_mut::<UiTextEdit>(edit)
        .unwrap()
        .caret_force_displayed = true;

    let s = section(registry, page, "code_edit");
    let code = add(registry, "code_edit", s);
    min_size(registry, code, [0.0, 130.0]);
    text_edit(registry, code, |t| {
        t.set_text(
            "// Spin every body a little.\nfn spin(bodies: &mut [Body]) {\n    \
             for b in bodies {\n        b.turn(0.25);\n    }\n}",
        )
    });
}

fn graph(registry: &mut Registry, page: Entity) {
    let graph = add(registry, "graph_edit", page);
    min_size(registry, graph, [SECTION, 320.0]);
    fill(registry, graph, 0);
    registry.get_mut::<UiGraphEdit>(graph).unwrap().show_menu = false;
    let mut nodes = vec![];
    for (i, title) in ["input", "mix", "output"].into_iter().enumerate() {
        let n = add_text(registry, "graph_node", graph, t(title));
        registry
            .get_mut::<UiGraphElement>(n)
            .unwrap()
            .position_offset = [30.0 + 150.0 * i as f32, 60.0 + 50.0 * (i % 2) as f32];
        let port = msg("demo.port").with(args! { title: msg(format!("demo.{title}")) });
        add_text(registry, "label", n, port.into());
        let slot = GraphSlot {
            enable_left: i > 0,
            enable_right: i < 2,
            ..GraphSlot::default()
        };
        set_graph_slot(registry, n, 0, slot).unwrap();
        nodes.push(n);
    }
    connect_graph_nodes(registry, graph, nodes[0], 0, nodes[1], 0, false).unwrap();
    connect_graph_nodes(registry, graph, nodes[1], 0, nodes[2], 0, false).unwrap();
    let frame = add_text(registry, "graph_frame", graph, t("sources"));
    attach_graph_element_to_frame(registry, nodes[0], frame).unwrap();
    set_graph_element_selected(registry, nodes[1], true).unwrap();
}

fn views(registry: &mut Registry, page: Entity) {
    let s = section(registry, page, "sub_viewport");
    let target = registry.spawn((GpuTexture {
        width: 320,
        height: 180,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    let host = add(registry, "sub_viewport_container", s);
    let h = registry.get_mut::<UiSubViewportHost>(host).unwrap();
    (h.root, h.stretch) = (Some(target), true);
    min_size(registry, host, [SECTION, 168.0]);

    let s = section(registry, page, "video");
    let video = add(registry, "video_player", s);
    let v = registry.get_mut::<UiVideo>(video).unwrap();
    (v.playing, v.looping, v.expand) = (true, true, true);
    min_size(registry, video, [240.0, 136.0]);

    let s = section(registry, page, "joystick");
    let joystick = add(registry, "virtual_joystick", s);
    min_size(registry, joystick, [150.0, 150.0]);
}

fn ms(f: impl FnOnce()) -> f64 {
    let t = Instant::now();
    f();
    t.elapsed().as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// One run: the panel built in English with the Chinese font packed for Han, or when `reorder`
/// named for `zh-Hans` beside Traditional's face named for English, then the first switch to
/// Chinese and nine switches each way. Returns the first switch's frame and the later ones'.
fn run(cjk: &[u8], reorder: bool) -> (f64, Vec<f64>) {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut ui = UiTestApp::new();
    let renderer = RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 1920,
            height: 1080,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    ui.app.add_module(renderer).unwrap();
    ui.app.add_module(I18nModule::default()).unwrap();
    ui.app.add_module(Demo).unwrap();
    let press = panel(ui.registry());
    ui.step();
    let font = text::spawn_font(ui.registry(), cjk.to_vec());
    ui.get_mut::<UiFont>(font).face = 2;
    if reorder {
        // Traditional's face named for English: every switch reorders the language fonts.
        let other = text::spawn_font(ui.registry(), cjk.to_vec());
        ui.get_mut::<UiFont>(other).face = 3;
        luna_i18n::set_languages(ui.registry(), &["en", "zh-Hans"]);
        luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[font]).unwrap();
        luna_i18n::set_fonts(ui.registry(), "en", &[other]).unwrap();
    } else {
        text::set_scripts(ui.registry(), font, &[*b"Hani"]);
    }
    for _ in 0..5 {
        ui.step();
    }
    assert_eq!(text::shown(ui.registry(), press), "Press me");

    let mut shaped = vec![];
    let mut switch = |ui: &mut UiTestApp, tag: &str| {
        luna_i18n::set_language(ui.registry(), tag).unwrap();
        let t = ms(|| ui.step());
        shaped.push(layout_stats(&ui.app.registry).unwrap().shaped_paragraphs);
        t
    };
    let first = switch(&mut ui, "zh-Hans");
    assert_eq!(text::shown(ui.registry(), press), "按我");
    let later = (0..9)
        .flat_map(|_| [switch(&mut ui, "en"), switch(&mut ui, "zh-Hans")])
        .collect();
    // Reordered fonts shape every shown paragraph again on every switch, not only the changed
    // texts' as the first switch does.
    let all = shaped[1..].iter().all(|&n| n >= shaped[0]);
    assert!(!reorder || all, "paragraphs shaped per switch: {shaped:?}");
    (first, later)
}

/// Five runs' medians of the first switch and of the later ones.
fn medians(reorder: bool) -> (f64, f64) {
    let cjk = std::fs::read(CJK).expect("the machine's Noto Sans CJK collection");
    let (mut firsts, mut later) = (vec![], vec![]);
    for _ in 0..5 {
        let (f, l) = run(&cjk, reorder);
        firsts.push(f);
        later.extend(l);
    }
    (median(firsts), median(later))
}

#[test]
#[ignore = "timing gate; run in release"]
fn a_panel_built_as_the_demo_s_switches_within_its_gate() {
    let (first, later) = medians(false);
    println!("first switch {first:.2} ms, later switches {later:.2} ms (medians)");
    assert!(first <= FIRST_GATE_MS, "first switch {first:.2} ms");
    assert!(later <= LATER_GATE_MS, "later switches {later:.2} ms");
}

/// Every switch reorders the language fonts, so every shown paragraph is shaped again whether
/// its text changed or not.
#[test]
#[ignore = "timing gate; run in release"]
fn a_switch_that_reorders_the_language_fonts_stays_within_its_gate() {
    let (first, later) = medians(true);
    println!("reordering: first switch {first:.2} ms, later switches {later:.2} ms (medians)");
    assert!(first <= REORDER_FIRST_GATE_MS, "first switch {first:.2} ms");
    assert!(
        later <= REORDER_LATER_GATE_MS,
        "later switches {later:.2} ms"
    );
}
