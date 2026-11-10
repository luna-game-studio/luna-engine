//! The default theme against Godot 4.7's: every item Godot sets, with Godot's values.

use std::collections::BTreeSet;

use luna_ecs::{Entity, Registry};
use luna_ui::draw::UiTexture;
use luna_ui::style::*;
use luna_ui::text::UiFont;

fn registry() -> Registry {
    let mut w = Registry::new();
    luna_ui::init(&mut w);
    w
}

fn theme(w: &Registry) -> Entity {
    default_theme(w).expect("the default theme")
}

fn get(w: &Registry, dt: u8, name: &str, ty: &str) -> ThemeValue {
    item(w, theme(w), dt, name, ty).unwrap_or_else(|| panic!("{ty}/{name} is set"))
}

fn color(w: &Registry, name: &str, ty: &str) -> [f32; 4] {
    get(w, DATA_COLOR, name, ty).color()
}

fn constant(w: &Registry, name: &str, ty: &str) -> i32 {
    get(w, DATA_CONSTANT, name, ty).int()
}

fn flat(w: &Registry, name: &str, ty: &str) -> UiStyleBoxFlat {
    let e = get(w, DATA_STYLEBOX, name, ty).entity().unwrap();
    *w.get::<UiStyleBoxFlat>(e)
        .unwrap_or_else(|| panic!("{ty}/{name} is a flat box"))
}

fn empty(w: &Registry, name: &str, ty: &str) -> UiStyleBoxEmpty {
    let e = get(w, DATA_STYLEBOX, name, ty).entity().unwrap();
    *w.get::<UiStyleBoxEmpty>(e)
        .unwrap_or_else(|| panic!("{ty}/{name} is an empty box"))
}

const STYLE_NORMAL: [f32; 4] = [0.1, 0.1, 0.1, 0.6];
const STYLE_PRESSED: [f32; 4] = [0.0, 0.0, 0.0, 0.6];
const STYLE_FOCUS: [f32; 4] = [1.0, 1.0, 1.0, 0.75];
const DEFAULT_BORDER: [f32; 4] = [0.8, 0.8, 0.8, 1.0];

#[test]
fn the_default_theme_sets_every_item_godot_sets_and_no_other() {
    let w = registry();
    let kind = |v: &ThemeValue| match v.data_type() {
        DATA_COLOR => "color",
        DATA_CONSTANT => "constant",
        DATA_FONT => "font",
        DATA_FONT_SIZE => "font_size",
        DATA_ICON => "icon",
        _ => "stylebox",
    };
    let ours: BTreeSet<String> = items(&w, theme(&w))
        .iter()
        .map(|(ty, name, v)| format!("{} {name} {ty}", kind(v)))
        .collect();
    let godot: BTreeSet<String> = include_str!("support/godot_default_theme_items.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    let missing: Vec<_> = godot.difference(&ours).collect();
    let extra: Vec<_> = ours.difference(&godot).collect();
    assert!(missing.is_empty(), "missing: {missing:?}");
    assert!(extra.is_empty(), "extra: {extra:?}");
    assert_eq!(ours.len(), 807);
}

#[test]
fn theme_defaults_and_variations_are_godot_s() {
    let w = registry();
    let t = *w.get::<UiTheme>(theme(&w)).unwrap();
    assert_eq!((t.default_font_size, t.default_base_scale), (16, 1.0));
    let font = t.default_font.expect("a default font");
    assert!(w.get::<UiFont>(font).is_some());
    for (variation, base) in [
        ("FlatButton", "Button"),
        ("FlatMenuButton", "MenuButton"),
        ("HeaderSmall", "Label"),
        ("HeaderMedium", "Label"),
        ("HeaderLarge", "Label"),
        ("GraphNodeTitleLabel", "Label"),
        ("GraphFrameTitleLabel", "Label"),
        ("TooltipPanel", "PopupPanel"),
        ("TooltipLabel", "Label"),
    ] {
        let got = type_variation_base(&w, theme(&w), variation);
        assert_eq!(got.as_deref(), Some(base), "{variation}");
    }
    let size = |ty| get(&w, DATA_FONT_SIZE, "font_size", ty).int();
    assert_eq!(
        [
            size("HeaderSmall"),
            size("HeaderMedium"),
            size("HeaderLarge")
        ],
        [20, 24, 28]
    );
    // Rich text's bold and italic faces vary the default font.
    let bold = get(&w, DATA_FONT, "bold_font", "RichTextLabel")
        .entity()
        .unwrap();
    let bold = *w.get::<UiFont>(bold).unwrap();
    assert_eq!((bold.base, bold.embolden), (Some(font), 1.2));
    let italics = get(&w, DATA_FONT, "italics_font", "RichTextLabel")
        .entity()
        .unwrap();
    assert_eq!(
        w.get::<UiFont>(italics).unwrap().transform,
        [1.0, 0.2, 0.0, 1.0]
    );
    // Most fonts are placeholders for the default.
    assert_eq!(get(&w, DATA_FONT, "font", "Button"), ThemeValue::Font(None));
    assert_eq!(
        get(&w, DATA_FONT_SIZE, "font_size", "Button"),
        ThemeValue::FontSize(-1)
    );
}

#[test]
fn shared_colours_match_godot() {
    let w = registry();
    let f = 0.875;
    for (name, ty, want) in [
        ("font_color", "Button", [f, f, f, 1.0]),
        ("font_color", "Tree", [0.7, 0.7, 0.7, 1.0]),
        ("font_color", "ItemList", [0.65, 0.65, 0.65, 1.0]),
        ("font_hover_color", "Button", [0.95, 0.95, 0.95, 1.0]),
        ("font_focus_color", "Button", [0.95, 0.95, 0.95, 1.0]),
        ("font_disabled_color", "Button", [f, f, f, 0.5]),
        ("font_placeholder_color", "LineEdit", [f, f, f, 0.6]),
        ("font_pressed_color", "Button", [1.0; 4]),
        ("selection_color", "LineEdit", [0.5, 0.5, 0.5, 1.0]),
        ("font_color", "Label", [1.0; 4]),
        ("connection_rim_color", "GraphEdit", STYLE_NORMAL),
        ("completion_scroll_color", "CodeEdit", [1.0, 1.0, 1.0, 0.29]),
    ] {
        assert_eq!(color(&w, name, ty), want, "{ty}/{name}");
    }
}

#[test]
fn style_boxes_match_godot() {
    let w = registry();
    let panel = flat(&w, "panel", "Panel");
    assert_eq!(panel.bg_color, STYLE_NORMAL);
    assert_eq!(panel.content_margins, [0.0; 4]);

    let normal = flat(&w, "normal", "Button");
    assert_eq!(normal.content_margins, [4.0; 4]);
    assert_eq!(normal.corner_radii, [3; 4]);
    assert_eq!(normal.corner_detail, 5);
    assert!(normal.anti_aliasing && normal.draw_center);
    assert_eq!(normal.border_widths, [0; 4]);
    assert_eq!(
        flat(&w, "hover", "Button").bg_color,
        [0.225, 0.225, 0.225, 0.6]
    );
    assert_eq!(flat(&w, "pressed", "Button").bg_color, STYLE_PRESSED);
    assert_eq!(
        flat(&w, "disabled", "Button").bg_color,
        [0.1, 0.1, 0.1, 0.3]
    );

    let focus = flat(&w, "focus", "Button");
    assert_eq!(focus.bg_color, STYLE_FOCUS);
    assert!(!focus.draw_center);
    assert_eq!(focus.border_widths, [2; 4]);
    assert_eq!(focus.expand_margins, [2.0; 4]);
    assert_eq!(focus.border_color, DEFAULT_BORDER);
    // One box serves every control's focus.
    let focus_of = |ty| get(&w, DATA_STYLEBOX, "focus", ty);
    assert_eq!(focus_of("Button"), focus_of("CheckBox"));
    assert_eq!(focus_of("Button"), focus_of("Label"));
    assert_eq!(
        get(&w, DATA_STYLEBOX, "hover", "Button"),
        get(&w, DATA_STYLEBOX, "hover", "MenuBar")
    );

    let opt = flat(&w, "normal_mirrored", "OptionButton");
    assert_eq!(opt.content_margins, [8.0, 4.0, 8.0, 4.0]);
    assert_ne!(
        get(&w, DATA_STYLEBOX, "normal", "OptionButton"),
        get(&w, DATA_STYLEBOX, "normal_mirrored", "OptionButton")
    );
    assert_eq!(empty(&w, "hover", "CheckBox").content_margins, [4.0; 4]);
    assert_eq!(
        empty(&w, "normal", "CheckButton").content_margins,
        [6.0, 4.0, 6.0, 4.0]
    );
    assert_eq!(empty(&w, "normal", "FlatButton").content_margins, [4.0; 4]);
    // Godot's float product 0.6 × 0.85.
    assert_eq!(
        flat(&w, "pressed", "FlatButton").bg_color,
        [0.0, 0.0, 0.0, 0.6f32 * 0.85]
    );
    assert_eq!(empty(&w, "normal", "Label").content_margins, [-1.0; 4]);

    let line_edit = flat(&w, "normal", "LineEdit");
    assert_eq!(line_edit.border_widths, [0, 0, 0, 2]);
    assert_eq!(line_edit.border_color, [0.0, 0.0, 0.0, 0.6]);
    assert_eq!(
        flat(&w, "read_only", "TextEdit").border_color,
        [0.0, 0.0, 0.0, 0.3]
    );

    let progress = flat(&w, "background", "ProgressBar");
    assert_eq!(
        (
            progress.content_margins,
            progress.corner_radii,
            progress.corner_detail
        ),
        ([2.0; 4], [6; 4], 6)
    );
    let scroll = flat(&w, "scroll", "HScrollBar");
    assert_eq!(
        (scroll.content_margins, scroll.corner_radii),
        ([0.0, 4.0, 0.0, 4.0], [10; 4])
    );
    assert_eq!(
        flat(&w, "grabber_pressed", "VScrollBar").bg_color,
        [0.75; 4]
    );

    let scroll_focus = flat(&w, "focus", "ScrollContainer");
    assert_eq!(scroll_focus.expand_margins, [4.0; 4]);
    assert_eq!(scroll_focus.border_color, STYLE_FOCUS);

    let joystick = flat(&w, "normal_joystick", "VirtualJoystick");
    assert_eq!(
        (joystick.corner_detail, joystick.border_widths),
        (20, [4; 4])
    );
    assert!(!joystick.draw_center);

    let border = flat(&w, "embedded_border", "Window");
    assert_eq!(border.content_margins, [10.0, 28.0, 10.0, 8.0]);
    assert_eq!(border.expand_margins, [8.0, 32.0, 8.0, 6.0]);
    let dialog = flat(&w, "panel", "AcceptDialog");
    assert_eq!(
        (dialog.content_margins, dialog.corner_radii),
        ([8.0; 4], [0; 4])
    );

    let e = get(&w, DATA_STYLEBOX, "separator", "PopupMenu")
        .entity()
        .unwrap();
    let sep = *w.get::<UiStyleBoxLine>(e).unwrap();
    assert_eq!(sep.thickness, 1);
    assert_eq!(sep.content_margins, [4.0, 0.0, 4.0, 0.0]);
    assert_eq!(
        (sep.grow_begin, sep.grow_end, sep.vertical),
        (1.0, 1.0, false)
    );
    let e = get(&w, DATA_STYLEBOX, "separator", "VSeparator")
        .entity()
        .unwrap();
    let vsep = *w.get::<UiStyleBoxLine>(e).unwrap();
    assert_eq!(
        (vsep.vertical, vsep.content_margins),
        (true, [0.0, 4.0, 0.0, 4.0])
    );

    let popup = flat(&w, "panel", "PopupMenu");
    assert_eq!(popup.border_widths, [2; 4]);
    assert_eq!(popup.border_color, [0.175, 0.175, 0.175, 1.0]);

    let titlebar = flat(&w, "titlebar", "GraphNode");
    for (got, want) in titlebar.bg_color.iter().zip([0.37, 0.37, 0.37, 0.6]) {
        assert!((got - want).abs() < 1e-6);
    }
    let selected = flat(&w, "titlebar_selected", "GraphNode");
    assert_eq!(selected.content_margins, [18.0, 12.0, 18.0, 12.0]);
    assert_eq!(selected.bg_color, [1.0, 0.625, 0.625, 0.6]);
    let frame = flat(&w, "panel", "GraphFrame");
    assert_eq!(frame.expand_margins, [0.0, 38.0, 0.0, 0.0]);
    assert_eq!(frame.border_widths, [2; 4]);

    assert_eq!(
        flat(&w, "panel", "Tree").content_margins,
        [4.0, 4.0, 4.0, 5.0]
    );
    assert_eq!(
        flat(&w, "button_hover", "Tree").bg_color,
        [0.225, 0.225, 0.225, 0.6]
    );

    let tab = flat(&w, "tab_selected", "TabBar");
    assert_eq!(
        (tab.border_widths, tab.corner_radii),
        ([0, 2, 0, 0], [0; 4])
    );
    assert_eq!(tab.border_color, STYLE_FOCUS);
    let unselected = flat(&w, "tab_unselected", "TabContainer");
    assert_eq!(unselected.border_widths, [1, 0, 1, 0]);
    assert_eq!(
        flat(&w, "tab_hovered", "TabBar").bg_color,
        [0.1, 0.1, 0.1, 0.3]
    );

    let circle = flat(&w, "picker_focus_circle", "ColorPicker");
    assert_eq!((circle.corner_radii, circle.corner_detail), ([256; 4], 20));
    let preset = flat(&w, "preset_fg", "ColorPresetButton");
    assert_eq!((preset.corner_radii, preset.corner_detail), ([2; 4], 2));
    assert!(!preset.anti_aliasing);
    let tooltip = flat(&w, "panel", "TooltipPanel");
    assert_eq!(tooltip.content_margins, [8.0, 2.0, 8.0, 2.0]);
    assert_eq!(tooltip.bg_color, [0.0, 0.0, 0.0, 0.5]);
    let foldable = flat(&w, "panel", "FoldableContainer");
    assert_eq!(foldable.corner_radii, [0, 0, 3, 3]);
    assert_eq!(
        flat(&w, "title_panel", "FoldableContainer").corner_radii,
        [3, 3, 0, 0]
    );
    let camera = flat(&w, "camera", "GraphEditMinimap");
    assert_eq!(
        (camera.border_widths, camera.corner_radii),
        ([1; 4], [0; 4])
    );
}

#[test]
fn corner_detail_follows_the_radius() {
    let w = registry();
    // Radius 0 → 1 (clamped), 2 → 3, 3 → 5, 4, 6, 10 and 10000 → 6.
    assert_eq!(flat(&w, "panel", "AcceptDialog").corner_detail, 1);
    assert_eq!(flat(&w, "node", "GraphEditMinimap").corner_detail, 3);
    assert_eq!(flat(&w, "normal", "Button").corner_detail, 5);
    assert_eq!(flat(&w, "slider", "HSlider").corner_detail, 6);
    assert_eq!(flat(&w, "fill", "ProgressBar").corner_detail, 6);
    assert_eq!(flat(&w, "grabber", "HScrollBar").corner_detail, 6);
    assert_eq!(flat(&w, "normal_tip", "VirtualJoystick").corner_detail, 20);
}

#[test]
fn constants_match_godot() {
    let w = registry();
    for (name, ty, want) in [
        ("separation", "BoxContainer", 4),
        ("separation", "HBoxContainer", 4),
        ("separation", "SplitContainer", 12),
        ("minimum_grab_thickness", "SplitContainer", 6),
        ("h_separation", "Button", 4),
        ("line_spacing", "Label", 3),
        ("line_spacing", "TextEdit", 4),
        ("minimum_character_width", "LineEdit", 4),
        ("title_height", "Window", 36),
        ("close_h_offset", "Window", 18),
        ("item_margin", "Tree", 16),
        ("scrollbar_margin_left", "Tree", -1),
        ("dragging_unfold_wait_msec", "Tree", 500),
        ("sv_width", "ColorPicker", 256),
        ("thumbnail_size", "FileDialog", 64),
        ("port_hotzone_outer_extent", "GraphEdit", 26),
        ("underline_alpha", "RichTextLabel", 50),
        ("buttons_width", "SpinBox", 16),
    ] {
        assert_eq!(constant(&w, name, ty), want, "{ty}/{name}");
    }
}

#[test]
fn icons_are_godot_s_svgs_at_their_size() {
    let w = registry();
    let svg = w.blob_id(luna_ui::draw::SVG_BLOB).unwrap();
    let icon = |name, ty| get(&w, DATA_ICON, name, ty).entity().unwrap();
    let checked = icon("checked", "CheckBox");
    let t = *w.get::<UiTexture>(checked).unwrap();
    assert_eq!((t.width, t.height), (16, 16));
    assert!(w.blob(checked, svg).unwrap().starts_with(b"<svg"));
    assert_eq!(checked, icon("checked", "PopupMenu"), "one entity per icon");
    let toggle = *w.get::<UiTexture>(icon("checked", "CheckButton")).unwrap();
    assert_eq!((toggle.width, toggle.height), (32, 16));
    let hue = *w
        .get::<UiTexture>(icon("color_hue", "ColorPicker"))
        .unwrap();
    assert_eq!((hue.width, hue.height), (800, 6));
    let svgs = items(&w, theme(&w))
        .into_iter()
        .filter_map(|(_, _, v)| v.entity().filter(|_| v.data_type() == DATA_ICON))
        .filter(|&e| w.blob(e, svg).is_some())
        .collect::<BTreeSet<_>>();
    // Of Godot's 98 icons, error_icon is only the fallback and some are not used by items.
    let fallback = w.get::<UiThemeFallbacks>(theme(&w)).unwrap().icon.unwrap();
    assert!(w.blob(fallback, svg).is_some());
    assert!(svgs.len() > 80, "{} icons in items", svgs.len());
    let textures = w
        .children(theme(&w))
        .filter(|&e| w.blob(e, svg).is_some())
        .count();
    assert_eq!(textures, 98);
}
