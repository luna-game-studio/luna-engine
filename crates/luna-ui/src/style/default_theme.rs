//! The default theme: Godot's `fill_default_theme`, value for value, built into the singleton
//! theme entity `luna.ui.default_theme` at the theme scale (`UiSettings::theme_scale`, clamped
//! to 0.5–8). Godot's scale quirks are kept: some values are not scaled, some truncated rather
//! than rounded, the dialog panel's margins are scaled twice.
//!
//! The style boxes, icons and fonts it makes are children of the theme entity: rebuilding the
//! theme (a new scale or default font) despawns and remakes them. Icons are texture entities
//! with an `svg` blob, rasterised when first drawn.

use std::collections::{BTreeMap, HashMap};

use luna_ecs::{Component, Entity, Registry};

use super::icons::ICONS;
use super::stylebox::*;
use super::theme::*;
use crate::draw::{PIXELS_BLOB, SVG_BLOB, UiTexture};
use crate::text::UiFont;

type Color = [f32; 4];

const fn rgb(r: f32, g: f32, b: f32) -> Color {
    [r, g, b, 1.0]
}

fn mul(a: Color, b: Color) -> Color {
    std::array::from_fn(|i| a[i] * b[i])
}

const DEFAULT_FONT_SIZE: f32 = 16.0;
const DEFAULT_MARGIN: f32 = 4.0;
const DEFAULT_CORNER_RADIUS: i32 = 3;
const BLACK: Color = rgb(0.0, 0.0, 0.0);
const WHITE: Color = rgb(1.0, 1.0, 1.0);

/// Collects the theme's items and spawns its resources.
struct Builder<'w> {
    w: &'w mut Registry,
    theme: Entity,
    s: f32,
    items: BTreeMap<(u32, u32, u8), [u8; 16]>,
    variations: Vec<(u32, u32)>,
    icons: HashMap<&'static str, Entity>,
}

impl Builder<'_> {
    fn set(&mut self, name: &str, ty: &str, v: ThemeValue) {
        let (ty, name) = (self.w.intern(ty).0, self.w.intern(name).0);
        self.items.insert((ty, name, v.data_type()), v.to_bytes());
    }

    fn color(&mut self, name: &str, ty: &str, c: Color) {
        self.set(name, ty, ThemeValue::Color(c));
    }

    fn constant(&mut self, name: &str, ty: &str, v: i32) {
        self.set(name, ty, ThemeValue::Constant(v));
    }

    fn font(&mut self, name: &str, ty: &str, f: Option<Entity>) {
        self.set(name, ty, ThemeValue::Font(f));
    }

    fn font_size(&mut self, name: &str, ty: &str, v: i32) {
        self.set(name, ty, ThemeValue::FontSize(v));
    }

    fn icon(&mut self, name: &str, ty: &str, icon: &str) {
        let e = self.icons[icon];
        self.set(name, ty, ThemeValue::Icon(Some(e)));
    }

    fn texture(&mut self, name: &str, ty: &str, e: Entity) {
        self.set(name, ty, ThemeValue::Icon(Some(e)));
    }

    fn style(&mut self, name: &str, ty: &str, e: Entity) {
        self.set(name, ty, ThemeValue::StyleBox(Some(e)));
    }

    fn variation(&mut self, variation: &str, base: &str) {
        let (v, b) = (self.w.intern(variation).0, self.w.intern(base).0);
        self.variations.retain(|p| p.0 != v);
        self.variations.push((v, b));
    }

    /// Spawns a resource owned by the theme.
    fn spawn<C: Component>(&mut self, c: C) -> Entity {
        let e = self.w.spawn((c,));
        self.w.attach(e, self.theme, None).unwrap();
        e
    }

    /// `round(v * scale)`.
    fn r(&self, v: f32) -> i32 {
        (v * self.s).round() as i32
    }

    /// `v * scale` truncated, where Godot passes a float to an int.
    fn t(&self, v: f32) -> i32 {
        (v * self.s) as i32
    }

    /// Godot's `make_flat_stylebox`.
    fn flat(
        &self,
        c: Color,
        m: [f32; 4],
        radius: i32,
        center: bool,
        border: i32,
    ) -> UiStyleBoxFlat {
        let detail = ((1.5 * radius as f32).ceil().min(6.0) * self.s) as i32;
        UiStyleBoxFlat {
            bg_color: c,
            content_margins: m.map(|v| (v * self.s).round()),
            corner_radii: [self.r(radius as f32); 4],
            anti_aliasing: true,
            corner_detail: detail.clamp(1, 20),
            draw_center: center,
            border_widths: [self.r(border as f32); 4],
            ..UiStyleBoxFlat::default()
        }
    }

    /// `make_flat_stylebox(c)` with the default margins.
    fn fl(&self, c: Color) -> UiStyleBoxFlat {
        self.flat(c, [DEFAULT_MARGIN; 4], DEFAULT_CORNER_RADIUS, true, 0)
    }

    /// `make_flat_stylebox(c, l, t, r, b)`.
    fn flm(&self, c: Color, m: [f32; 4]) -> UiStyleBoxFlat {
        self.flat(c, m, DEFAULT_CORNER_RADIUS, true, 0)
    }

    /// Godot's `make_empty_stylebox`.
    fn empty(&self, m: [f32; 4]) -> UiStyleBoxEmpty {
        UiStyleBoxEmpty {
            content_margins: m.map(|v| (v * self.s).round()),
        }
    }

    /// Godot's `sb_expand`.
    fn expand(&self, mut b: UiStyleBoxFlat, m: [f32; 4]) -> UiStyleBoxFlat {
        b.expand_margins = m.map(|v| (v * self.s).round());
        b
    }
}

/// An SVG's `width` and `height` attributes.
fn svg_size(svg: &[u8]) -> [f32; 2] {
    let text = std::str::from_utf8(svg).unwrap_or("");
    let tag = text.split("<svg").nth(1).and_then(|t| t.split('>').next());
    let attr = |name: &str| {
        let tag = tag?;
        let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        tag[at..].split('"').next()?.parse::<f32>().ok()
    };
    [
        attr("width").unwrap_or(16.0),
        attr("height").unwrap_or(16.0),
    ]
}

/// Builds the default theme at `scale` with `font` (none: the built-in Open Sans) into the
/// `luna.ui.default_theme` entity, replacing what an earlier build made.
pub(crate) fn build(registry: &mut Registry, scale: f32, font: Option<Entity>) -> Entity {
    let s = scale.clamp(0.5, 8.0);
    let theme = registry.singleton(DEFAULT_THEME);
    let old: Vec<Entity> = registry.children(theme).collect();
    for e in old {
        registry.despawn(e);
    }
    let mut b = Builder {
        w: registry,
        theme,
        s,
        items: BTreeMap::new(),
        variations: vec![],
        icons: HashMap::new(),
    };
    let svg = b.w.register_blob(SVG_BLOB);
    for &(name, bytes) in ICONS {
        let [w, h] = svg_size(bytes);
        let tex = UiTexture {
            width: (w * s).round() as u32,
            height: (h * s).round() as u32,
        };
        let e = b.spawn(tex);
        b.w.set_blob(e, svg, bytes.to_vec());
        b.icons.insert(name, e);
    }
    let default_font = match font {
        Some(f) => f,
        None => b.spawn(UiFont::default()),
    };
    let slant = [1.0, 0.2, 0.0, 1.0];
    let base = Some(default_font);
    let bold = b.spawn(UiFont {
        base,
        embolden: 1.2,
        ..UiFont::default()
    });
    let bold_italics = b.spawn(UiFont {
        base,
        embolden: 1.2,
        transform: slant,
        ..UiFont::default()
    });
    let italics = b.spawn(UiFont {
        base,
        transform: slant,
        ..UiFont::default()
    });
    fill(&mut b, [bold, bold_italics, italics]);
    let default_style = b.flat(rgb(1.0, 0.365, 0.365), [4.0; 4], 0, false, 2);
    let fallbacks = UiThemeFallbacks {
        icon: Some(b.icons["error_icon"]),
        stylebox: Some(b.spawn(default_style)),
    };
    let items: Vec<u8> = (b.items.iter())
        .flat_map(|(&(ty, name, dt), value)| {
            let mut r = Vec::with_capacity(28);
            r.extend_from_slice(&ty.to_le_bytes());
            r.extend_from_slice(&name.to_le_bytes());
            r.extend_from_slice(&[dt, 0, 0, 0]);
            r.extend_from_slice(value);
            r
        })
        .collect();
    let mut variations = std::mem::take(&mut b.variations);
    variations.sort();
    let variations: Vec<u8> = (variations.iter())
        .flat_map(|(v, base)| [v.to_le_bytes(), base.to_le_bytes()].concat())
        .collect();
    let t = UiTheme {
        default_font: Some(default_font),
        default_font_size: (DEFAULT_FONT_SIZE * s).round() as i32,
        default_base_scale: s,
    };
    registry.insert(theme, (t, fallbacks));
    let (items_blob, variations_blob) = (
        registry.register_blob(ITEMS_BLOB),
        registry.register_blob(VARIATIONS_BLOB),
    );
    registry.set_blob(theme, items_blob, items);
    registry.set_blob(theme, variations_blob, variations);
    theme
}

/// `fill_default_theme` (`scene/theme/default_theme.cpp`), in its order.
fn fill(b: &mut Builder, [bold_font, bold_italics_font, italics_font]: [Entity; 3]) {
    let s = b.s;
    let none = None;

    // Font colors
    let control_font_color = rgb(0.875, 0.875, 0.875);
    let control_font_low_color = rgb(0.7, 0.7, 0.7);
    let control_font_lower_color = rgb(0.65, 0.65, 0.65);
    let control_font_hover_color = rgb(0.95, 0.95, 0.95);
    let control_font_focus_color = rgb(0.95, 0.95, 0.95);
    let control_font_disabled_color = mul(control_font_color, [1.0, 1.0, 1.0, 0.5]);
    let control_font_placeholder_color = [0.875, 0.875, 0.875, 0.6];
    let control_font_pressed_color = rgb(1.0, 1.0, 1.0);
    let control_selection_color = rgb(0.5, 0.5, 0.5);

    // StyleBox colors
    let style_normal_color = [0.1, 0.1, 0.1, 0.6];
    let style_hover_color = [0.225, 0.225, 0.225, 0.6];
    let style_hover_selected_color = [1.0, 1.0, 1.0, 0.4];
    let style_pressed_color = [0.0, 0.0, 0.0, 0.6];
    let style_disabled_color = [0.1, 0.1, 0.1, 0.3];
    let style_focus_color = [1.0, 1.0, 1.0, 0.75];
    let style_popup_color = [0.25, 0.25, 0.25, 1.0];
    let style_popup_border_color = [0.175, 0.175, 0.175, 1.0];
    let style_popup_hover_color = [0.4, 0.4, 0.4, 1.0];
    let style_selected_color = [1.0, 1.0, 1.0, 0.3];
    let style_progress_color = [1.0, 1.0, 1.0, 0.4];
    let style_separator_color = rgb(0.5, 0.5, 0.5);

    let m4 = [DEFAULT_MARGIN; 4];
    let m0 = [0.0; 4];

    // Panel
    let v = b.flm(style_normal_color, m0);
    let e = b.spawn(v);
    b.style("panel", "Panel", e);

    // Button
    let v = b.fl(style_normal_color);
    let button_normal_v = v;
    let button_normal = b.spawn(v);
    let v = b.fl(style_hover_color);
    let button_hover = b.spawn(v);
    let v = b.fl(style_pressed_color);
    let button_pressed_v = v;
    let button_pressed = b.spawn(v);
    let v = b.fl(style_disabled_color);
    let button_disabled = b.spawn(v);
    let mut focus_v = b.flat(style_focus_color, m4, DEFAULT_CORNER_RADIUS, false, 2);
    focus_v.expand_margins = [(2.0 * s).round(); 4];
    // CheckBox's `cbx_focus` is the same box with content margins round(4 * scale): set them
    // here, where they already are.
    focus_v.content_margins = [(4.0 * s).round(); 4];
    let focus = b.spawn(focus_v);

    b.style("normal", "Button", button_normal);
    b.style("hover", "Button", button_hover);
    b.style("pressed", "Button", button_pressed);
    b.style("disabled", "Button", button_disabled);
    b.style("focus", "Button", focus);

    b.font("font", "Button", none);
    b.font_size("font_size", "Button", -1);
    b.constant("outline_size", "Button", 0);

    b.color("font_color", "Button", control_font_color);
    b.color("font_pressed_color", "Button", control_font_pressed_color);
    b.color("font_hover_color", "Button", control_font_hover_color);
    b.color("font_focus_color", "Button", control_font_focus_color);
    b.color(
        "font_hover_pressed_color",
        "Button",
        control_font_pressed_color,
    );
    b.color("font_disabled_color", "Button", control_font_disabled_color);
    b.color("font_outline_color", "Button", BLACK);

    b.color("icon_normal_color", "Button", WHITE);
    b.color("icon_pressed_color", "Button", WHITE);
    b.color("icon_hover_color", "Button", WHITE);
    b.color("icon_hover_pressed_color", "Button", WHITE);
    b.color("icon_focus_color", "Button", WHITE);
    b.color("icon_disabled_color", "Button", [1.0, 1.0, 1.0, 0.4]);

    b.constant("h_separation", "Button", b.r(4.0));
    b.constant("icon_max_width", "Button", 0);

    b.constant("align_to_largest_stylebox", "Button", 0);

    // MenuBar
    b.style("normal", "MenuBar", button_normal);
    b.style("hover", "MenuBar", button_hover);
    b.style("pressed", "MenuBar", button_pressed);
    b.style("disabled", "MenuBar", button_disabled);

    b.font("font", "MenuBar", none);
    b.font_size("font_size", "MenuBar", -1);
    b.constant("outline_size", "MenuBar", 0);

    b.color("font_color", "MenuBar", control_font_color);
    b.color("font_pressed_color", "MenuBar", control_font_pressed_color);
    b.color("font_hover_color", "MenuBar", control_font_hover_color);
    b.color("font_focus_color", "MenuBar", control_font_focus_color);
    b.color(
        "font_hover_pressed_color",
        "MenuBar",
        control_font_pressed_color,
    );
    b.color(
        "font_disabled_color",
        "MenuBar",
        control_font_disabled_color,
    );
    b.color("font_outline_color", "MenuBar", BLACK);

    b.constant("h_separation", "MenuBar", b.r(4.0));

    // LinkButton
    b.style("focus", "LinkButton", focus);

    b.font("font", "LinkButton", none);
    b.font_size("font_size", "LinkButton", -1);

    b.color("font_color", "LinkButton", control_font_color);
    b.color(
        "font_pressed_color",
        "LinkButton",
        control_font_pressed_color,
    );
    b.color("font_hover_color", "LinkButton", control_font_hover_color);
    b.color("font_focus_color", "LinkButton", control_font_focus_color);
    b.color("font_outline_color", "LinkButton", BLACK);

    b.constant("outline_size", "LinkButton", 0);
    b.constant("underline_spacing", "LinkButton", b.r(2.0));

    // OptionButton
    b.style("focus", "OptionButton", focus);

    let opt = [
        2.0 * DEFAULT_MARGIN,
        DEFAULT_MARGIN,
        2.0 * DEFAULT_MARGIN,
        DEFAULT_MARGIN,
    ];
    for suffix in ["", "_mirrored"] {
        for (state, c) in [
            ("normal", style_normal_color),
            ("hover", style_hover_color),
            ("pressed", style_pressed_color),
            ("disabled", style_disabled_color),
        ] {
            let v = b.flm(c, opt);
            let e = b.spawn(v);
            b.style(&format!("{state}{suffix}"), "OptionButton", e);
        }
    }

    b.icon("arrow", "OptionButton", "option_button_arrow");

    b.font("font", "OptionButton", none);
    b.font_size("font_size", "OptionButton", -1);

    b.color("font_color", "OptionButton", control_font_color);
    b.color(
        "font_pressed_color",
        "OptionButton",
        control_font_pressed_color,
    );
    b.color("font_hover_color", "OptionButton", control_font_hover_color);
    b.color(
        "font_hover_pressed_color",
        "OptionButton",
        control_font_pressed_color,
    );
    b.color("font_focus_color", "OptionButton", control_font_focus_color);
    b.color(
        "font_disabled_color",
        "OptionButton",
        control_font_disabled_color,
    );
    b.color("font_outline_color", "OptionButton", BLACK);

    b.constant("h_separation", "OptionButton", b.r(4.0));
    b.constant("arrow_margin", "OptionButton", b.r(4.0));
    b.constant("outline_size", "OptionButton", 0);
    b.constant("modulate_arrow", "OptionButton", 0);

    // MenuButton
    b.style("normal", "MenuButton", button_normal);
    b.style("pressed", "MenuButton", button_pressed);
    b.style("hover", "MenuButton", button_hover);
    b.style("disabled", "MenuButton", button_disabled);
    b.style("focus", "MenuButton", focus);

    b.font("font", "MenuButton", none);
    b.font_size("font_size", "MenuButton", -1);

    b.color("font_color", "MenuButton", control_font_color);
    b.color(
        "font_pressed_color",
        "MenuButton",
        control_font_pressed_color,
    );
    b.color("font_hover_color", "MenuButton", control_font_hover_color);
    b.color("font_focus_color", "MenuButton", control_font_focus_color);
    b.color("font_disabled_color", "MenuButton", [1.0, 1.0, 1.0, 0.3]);
    b.color("font_outline_color", "MenuButton", BLACK);

    b.constant("h_separation", "MenuButton", b.r(4.0));
    b.constant("outline_size", "MenuButton", 0);

    // CheckBox
    let cbx_empty = b.spawn(UiStyleBoxEmpty {
        content_margins: [(4.0 * s).round(); 4],
    });

    for state in ["normal", "pressed", "disabled", "hover", "hover_pressed"] {
        b.style(state, "CheckBox", cbx_empty);
    }
    b.style("focus", "CheckBox", focus);

    for icon in [
        "checked",
        "checked_disabled",
        "unchecked",
        "unchecked_disabled",
        "radio_checked",
        "radio_checked_disabled",
        "radio_unchecked",
        "radio_unchecked_disabled",
    ] {
        b.icon(icon, "CheckBox", icon);
    }

    b.font("font", "CheckBox", none);
    b.font_size("font_size", "CheckBox", -1);

    b.color("font_color", "CheckBox", control_font_color);
    b.color("font_pressed_color", "CheckBox", control_font_pressed_color);
    b.color("font_hover_color", "CheckBox", control_font_hover_color);
    b.color(
        "font_hover_pressed_color",
        "CheckBox",
        control_font_pressed_color,
    );
    b.color("font_focus_color", "CheckBox", control_font_focus_color);
    b.color(
        "font_disabled_color",
        "CheckBox",
        control_font_disabled_color,
    );
    b.color("font_outline_color", "CheckBox", BLACK);

    b.constant("h_separation", "CheckBox", b.r(4.0));
    b.constant("check_v_offset", "CheckBox", 0);
    b.constant("outline_size", "CheckBox", 0);

    b.color("checkbox_checked_color", "CheckBox", WHITE);
    b.color("checkbox_unchecked_color", "CheckBox", WHITE);

    // CheckButton
    let cb_empty = b.spawn(UiStyleBoxEmpty {
        content_margins: [6.0, 4.0, 6.0, 4.0].map(|v: f32| (v * s).round()),
    });

    for state in ["normal", "pressed", "disabled", "hover", "hover_pressed"] {
        b.style(state, "CheckButton", cb_empty);
    }
    b.style("focus", "CheckButton", focus);

    for (item, icon) in [
        ("checked", "toggle_on"),
        ("checked_disabled", "toggle_on_disabled"),
        ("unchecked", "toggle_off"),
        ("unchecked_disabled", "toggle_off_disabled"),
        ("checked_mirrored", "toggle_on_mirrored"),
        ("checked_disabled_mirrored", "toggle_on_disabled_mirrored"),
        ("unchecked_mirrored", "toggle_off_mirrored"),
        (
            "unchecked_disabled_mirrored",
            "toggle_off_disabled_mirrored",
        ),
    ] {
        b.icon(item, "CheckButton", icon);
    }

    b.font("font", "CheckButton", none);
    b.font_size("font_size", "CheckButton", -1);

    b.color("font_color", "CheckButton", control_font_color);
    b.color(
        "font_pressed_color",
        "CheckButton",
        control_font_pressed_color,
    );
    b.color("font_hover_color", "CheckButton", control_font_hover_color);
    b.color(
        "font_hover_pressed_color",
        "CheckButton",
        control_font_pressed_color,
    );
    b.color("font_focus_color", "CheckButton", control_font_focus_color);
    b.color(
        "font_disabled_color",
        "CheckButton",
        control_font_disabled_color,
    );
    b.color("font_outline_color", "CheckButton", BLACK);

    b.constant("h_separation", "CheckButton", b.r(4.0));
    b.constant("check_v_offset", "CheckButton", 0);
    b.constant("outline_size", "CheckButton", 0);

    b.color("button_checked_color", "CheckButton", WHITE);
    b.color("button_unchecked_color", "CheckButton", WHITE);

    // Button variations
    b.variation("FlatButton", "Button");
    b.variation("FlatMenuButton", "MenuButton");

    // Each side: the normal button's margin plus its border width.
    let flat_button_normal = b.spawn(UiStyleBoxEmpty {
        content_margins: std::array::from_fn(|i| {
            button_normal_v.content_margins[i] + button_normal_v.border_widths[i] as f32
        }),
    });
    let flat_button_pressed = b.spawn(UiStyleBoxFlat {
        bg_color: mul(style_pressed_color, [1.0, 1.0, 1.0, 0.85]),
        ..button_pressed_v
    });

    for ty in ["FlatButton", "FlatMenuButton"] {
        b.style("normal", ty, flat_button_normal);
        b.style("hover", ty, flat_button_normal);
        b.style("pressed", ty, flat_button_pressed);
        b.style("disabled", ty, flat_button_normal);
    }

    // Label
    let e = b.spawn(UiStyleBoxEmpty::default());
    b.style("normal", "Label", e);
    b.style("focus", "Label", focus);
    b.font("font", "Label", none);
    b.font_size("font_size", "Label", -1);

    b.color("font_color", "Label", WHITE);
    b.color("font_shadow_color", "Label", [0.0; 4]);
    b.color("font_outline_color", "Label", BLACK);

    b.constant("shadow_offset_x", "Label", b.r(1.0));
    b.constant("shadow_offset_y", "Label", b.r(1.0));
    b.constant("outline_size", "Label", 0);
    b.constant("shadow_outline_size", "Label", b.r(1.0));
    b.constant("line_spacing", "Label", b.r(3.0));

    // Header sizes are not scaled.
    for (ty, add) in [("HeaderSmall", 4), ("HeaderMedium", 8), ("HeaderLarge", 12)] {
        b.variation(ty, "Label");
        b.font_size("font_size", ty, DEFAULT_FONT_SIZE as i32 + add);
    }

    // LineEdit
    let mut v = b.fl(style_normal_color);
    // The bottom border is not scaled.
    v.border_widths[SIDE_BOTTOM] = 2;
    v.border_color = style_pressed_color;
    let style_line_edit = b.spawn(v);
    b.style("normal", "LineEdit", style_line_edit);

    b.style("focus", "LineEdit", focus);

    let mut v = b.fl(style_disabled_color);
    v.border_widths[SIDE_BOTTOM] = 2;
    v.border_color = mul(style_pressed_color, [1.0, 1.0, 1.0, 0.5]);
    let style_line_edit_read_only = b.spawn(v);
    b.style("read_only", "LineEdit", style_line_edit_read_only);

    b.font("font", "LineEdit", none);
    b.font_size("font_size", "LineEdit", -1);

    b.color("font_color", "LineEdit", control_font_color);
    b.color(
        "font_selected_color",
        "LineEdit",
        control_font_pressed_color,
    );
    b.color(
        "font_uneditable_color",
        "LineEdit",
        control_font_disabled_color,
    );
    b.color(
        "font_placeholder_color",
        "LineEdit",
        control_font_placeholder_color,
    );
    b.color("font_outline_color", "LineEdit", BLACK);
    b.color("caret_color", "LineEdit", control_font_hover_color);
    b.color("selection_color", "LineEdit", control_selection_color);
    b.color("clear_button_color", "LineEdit", control_font_color);
    b.color(
        "clear_button_color_pressed",
        "LineEdit",
        control_font_pressed_color,
    );

    b.constant("minimum_character_width", "LineEdit", 4);
    b.constant("outline_size", "LineEdit", 0);
    b.constant("caret_width", "LineEdit", 1);

    b.icon("clear", "LineEdit", "line_edit_clear");

    // ProgressBar
    let v = b.flat(style_disabled_color, [2.0; 4], 6, true, 0);
    let e = b.spawn(v);
    b.style("background", "ProgressBar", e);
    let v = b.flat(style_progress_color, [2.0; 4], 6, true, 0);
    let e = b.spawn(v);
    b.style("fill", "ProgressBar", e);

    b.font("font", "ProgressBar", none);
    b.font_size("font_size", "ProgressBar", -1);

    b.color("font_color", "ProgressBar", control_font_hover_color);
    b.color("font_outline_color", "ProgressBar", BLACK);

    b.constant("outline_size", "ProgressBar", 0);

    // TextEdit
    b.style("normal", "TextEdit", style_line_edit);
    b.style("focus", "TextEdit", focus);
    b.style("read_only", "TextEdit", style_line_edit_read_only);

    b.icon("tab", "TextEdit", "text_edit_tab");
    b.icon("space", "TextEdit", "text_edit_space");

    b.font("font", "TextEdit", none);
    b.font_size("font_size", "TextEdit", -1);

    b.color("background_color", "TextEdit", [0.0; 4]);
    b.color("font_color", "TextEdit", control_font_color);
    b.color("font_selected_color", "TextEdit", [0.0; 4]);
    b.color(
        "font_readonly_color",
        "TextEdit",
        control_font_disabled_color,
    );
    b.color(
        "font_placeholder_color",
        "TextEdit",
        control_font_placeholder_color,
    );
    b.color("font_outline_color", "TextEdit", BLACK);
    b.color("selection_color", "TextEdit", control_selection_color);
    b.color("current_line_color", "TextEdit", [0.25, 0.25, 0.26, 0.8]);
    b.color("caret_color", "TextEdit", control_font_color);
    b.color("caret_background_color", "TextEdit", BLACK);
    b.color("word_highlighted_color", "TextEdit", [0.5, 0.5, 0.5, 0.25]);
    b.color("search_result_color", "TextEdit", rgb(0.3, 0.3, 0.3));
    b.color(
        "search_result_border_color",
        "TextEdit",
        [0.3, 0.3, 0.3, 0.4],
    );

    b.constant("line_spacing", "TextEdit", b.r(4.0));
    b.constant("outline_size", "TextEdit", 0);
    b.constant("caret_width", "TextEdit", 1);
    b.constant("wrap_offset", "TextEdit", 10);

    // CodeEdit
    b.style("normal", "CodeEdit", style_line_edit);
    b.style("focus", "CodeEdit", focus);
    b.style("read_only", "CodeEdit", style_line_edit_read_only);
    let v = b.flm(style_normal_color, m0);
    let e = b.spawn(v);
    b.style("completion", "CodeEdit", e);

    for (item, icon) in [
        ("tab", "text_edit_tab"),
        ("space", "text_edit_space"),
        ("breakpoint", "breakpoint"),
        ("bookmark", "bookmark"),
        ("executing_line", "arrow_right"),
        ("can_fold", "arrow_down"),
        ("folded", "arrow_right"),
        ("can_fold_code_region", "region_unfolded"),
        ("folded_code_region", "region_folded"),
        ("folded_eol_icon", "text_edit_ellipsis"),
        ("completion_color_bg", "mini_checkerboard"),
    ] {
        b.icon(item, "CodeEdit", icon);
    }

    b.font("font", "CodeEdit", none);
    b.font_size("font_size", "CodeEdit", -1);

    b.color("background_color", "CodeEdit", [0.0; 4]);
    b.color(
        "completion_background_color",
        "CodeEdit",
        rgb(0.17, 0.16, 0.2),
    );
    b.color(
        "completion_selected_color",
        "CodeEdit",
        rgb(0.26, 0.26, 0.27),
    );
    b.color(
        "completion_existing_color",
        "CodeEdit",
        [0.87, 0.87, 0.87, 0.13],
    );
    let scroll = mul(control_font_pressed_color, [1.0, 1.0, 1.0, 0.29]);
    b.color("completion_scroll_color", "CodeEdit", scroll);
    let scroll_hovered = mul(control_font_pressed_color, [1.0, 1.0, 1.0, 0.4]);
    b.color(
        "completion_scroll_hovered_color",
        "CodeEdit",
        scroll_hovered,
    );
    b.color("font_color", "CodeEdit", control_font_color);
    b.color("font_selected_color", "CodeEdit", [0.0; 4]);
    b.color(
        "font_readonly_color",
        "CodeEdit",
        [0.875, 0.875, 0.875, 0.5],
    );
    b.color(
        "font_placeholder_color",
        "CodeEdit",
        control_font_placeholder_color,
    );
    b.color("font_outline_color", "CodeEdit", BLACK);
    b.color("selection_color", "CodeEdit", control_selection_color);
    b.color("bookmark_color", "CodeEdit", [0.5, 0.64, 1.0, 0.8]);
    b.color("breakpoint_color", "CodeEdit", rgb(0.9, 0.29, 0.3));
    b.color("executing_line_color", "CodeEdit", rgb(0.98, 0.89, 0.27));
    b.color("current_line_color", "CodeEdit", [0.25, 0.25, 0.26, 0.8]);
    b.color("code_folding_color", "CodeEdit", [0.8, 0.8, 0.8, 0.8]);
    b.color(
        "folded_code_region_color",
        "CodeEdit",
        [0.68, 0.46, 0.77, 0.2],
    );
    b.color("caret_color", "CodeEdit", control_font_color);
    b.color("caret_background_color", "CodeEdit", BLACK);
    b.color("brace_mismatch_color", "CodeEdit", rgb(1.0, 0.2, 0.2));
    b.color("line_number_color", "CodeEdit", [0.67, 0.67, 0.67, 0.4]);
    b.color("word_highlighted_color", "CodeEdit", [0.8, 0.9, 0.9, 0.15]);
    b.color(
        "line_length_guideline_color",
        "CodeEdit",
        [0.3, 0.5, 0.8, 0.1],
    );
    b.color("search_result_color", "CodeEdit", rgb(0.3, 0.3, 0.3));
    b.color(
        "search_result_border_color",
        "CodeEdit",
        [0.3, 0.3, 0.3, 0.4],
    );

    b.constant("completion_lines", "CodeEdit", 7);
    b.constant("completion_max_width", "CodeEdit", 50);
    b.constant("completion_scroll_width", "CodeEdit", 6);
    b.constant("line_spacing", "CodeEdit", b.r(4.0));
    b.constant("outline_size", "CodeEdit", 0);

    let empty_icon = b.spawn(UiTexture {
        width: 0,
        height: 0,
    });

    let v = b.flat(style_normal_color, [0.0, 4.0, 0.0, 4.0], 10, true, 0);
    let style_h_scrollbar = b.spawn(v);
    let v = b.flat(style_normal_color, [4.0, 0.0, 4.0, 0.0], 10, true, 0);
    let style_v_scrollbar = b.spawn(v);
    let v = b.flat(style_progress_color, m4, 10, true, 0);
    let style_scrollbar_grabber = b.spawn(v);
    let v = b.flat(style_focus_color, m4, 10, true, 0);
    let style_scrollbar_grabber_highlight = b.spawn(v);
    let c = mul(style_focus_color, rgb(0.75, 0.75, 0.75));
    let v = b.flat(c, m4, 10, true, 0);
    let style_scrollbar_grabber_pressed = b.spawn(v);

    // HScrollBar, VScrollBar
    for (ty, scroll) in [
        ("HScrollBar", style_h_scrollbar),
        ("VScrollBar", style_v_scrollbar),
    ] {
        b.style("scroll", ty, scroll);
        b.style("scroll_focus", ty, focus);
        b.style("grabber", ty, style_scrollbar_grabber);
        b.style("grabber_highlight", ty, style_scrollbar_grabber_highlight);
        b.style("grabber_pressed", ty, style_scrollbar_grabber_pressed);

        for item in [
            "increment",
            "increment_highlight",
            "increment_pressed",
            "decrement",
            "decrement_highlight",
            "decrement_pressed",
        ] {
            b.texture(item, ty, empty_icon);
        }
    }

    let v = b.flat(style_normal_color, m4, 4, true, 0);
    let style_slider = b.spawn(v);
    let v = b.flat(style_progress_color, m4, 4, true, 0);
    let style_slider_grabber = b.spawn(v);
    let v = b.flat(style_focus_color, m4, 4, true, 0);
    let style_slider_grabber_highlight = b.spawn(v);

    // HSlider, VSlider
    for (ty, tick) in [("HSlider", "hslider_tick"), ("VSlider", "vslider_tick")] {
        b.style("slider", ty, style_slider);
        b.style("grabber_area", ty, style_slider_grabber);
        b.style("grabber_area_highlight", ty, style_slider_grabber_highlight);

        b.icon("grabber", ty, "slider_grabber");
        b.icon("grabber_highlight", ty, "slider_grabber_hl");
        b.icon("grabber_disabled", ty, "slider_grabber_disabled");
        b.icon("tick", ty, tick);

        b.constant("center_grabber", ty, 0);
        b.constant("grabber_offset", ty, 0);
        b.constant("tick_offset", ty, 0);
    }

    // SpinBox
    b.variation("SpinBoxInnerLineEdit", "LineEdit");
    b.texture("updown", "SpinBox", empty_icon);
    for (dir, icon) in [("up", "value_up"), ("down", "value_down")] {
        for state in ["", "_hover", "_pressed", "_disabled"] {
            b.icon(&format!("{dir}{state}"), "SpinBox", icon);
        }
    }

    let unset = [-1.0; 4];
    for dir in ["up", "down"] {
        let v = b.empty(unset);
        let e = b.spawn(v);
        b.style(&format!("{dir}_background"), "SpinBox", e);
        b.style(
            &format!("{dir}_background_hovered"),
            "SpinBox",
            button_hover,
        );
        b.style(
            &format!("{dir}_background_pressed"),
            "SpinBox",
            button_pressed,
        );
        let v = b.empty(unset);
        let e = b.spawn(v);
        b.style(&format!("{dir}_background_disabled"), "SpinBox", e);
    }

    for dir in ["up", "down"] {
        b.color(
            &format!("{dir}_icon_modulate"),
            "SpinBox",
            control_font_color,
        );
        let hover = control_font_hover_color;
        b.color(&format!("{dir}_hover_icon_modulate"), "SpinBox", hover);
        b.color(&format!("{dir}_pressed_icon_modulate"), "SpinBox", hover);
        let disabled = control_font_disabled_color;
        b.color(
            &format!("{dir}_disabled_icon_modulate"),
            "SpinBox",
            disabled,
        );
    }

    for item in ["field_and_buttons_separator", "up_down_buttons_separator"] {
        let v = b.empty(unset);
        let e = b.spawn(v);
        b.style(item, "SpinBox", e);
    }

    b.constant("buttons_vertical_separation", "SpinBox", 0);
    b.constant("field_and_buttons_separation", "SpinBox", 2);
    b.constant("buttons_width", "SpinBox", 16);
    b.constant("set_min_buttons_width_from_icons", "SpinBox", 1);

    // ScrollContainer
    let e = b.spawn(UiStyleBoxEmpty::default());
    b.style("panel", "ScrollContainer", e);

    let mut v = b.fl(style_focus_color);
    v = b.expand(v, [4.0; 4]);
    v.border_widths = [b.r(2.0); 4];
    v.draw_center = false;
    v.border_color = style_focus_color;
    let e = b.spawn(v);
    b.style("focus", "ScrollContainer", e);

    b.icon(
        "scroll_hint_vertical",
        "ScrollContainer",
        "scroll_hint_vertical",
    );
    b.icon(
        "scroll_hint_horizontal",
        "ScrollContainer",
        "scroll_hint_horizontal",
    );
    b.color("scroll_hint_vertical_color", "ScrollContainer", BLACK);
    b.color("scroll_hint_horizontal_color", "ScrollContainer", BLACK);

    // Virtual Joystick
    let mut v = b.flat(style_normal_color, m0, 10000, false, b.t(4.0));
    v.corner_detail = b.t(24.0).clamp(1, 20);
    let style_joystick = b.spawn(v);
    let mut v = b.flat(style_normal_color, m0, 10000, true, 0);
    v.corner_detail = b.t(24.0).clamp(1, 20);
    let style_joystick_tip = b.spawn(v);

    b.style("normal_joystick", "VirtualJoystick", style_joystick);
    b.style("normal_tip", "VirtualJoystick", style_joystick_tip);
    b.style("pressed_joystick", "VirtualJoystick", style_joystick);
    b.style("pressed_tip", "VirtualJoystick", style_joystick_tip);

    // Window
    let window_m = [10.0, 28.0, 10.0, 8.0];
    let window_x = [8.0, 32.0, 8.0, 6.0];
    let v = b.flm(style_popup_color, window_m);
    let v = b.expand(v, window_x);
    let e = b.spawn(v);
    b.style("embedded_border", "Window", e);
    let v = b.flm(style_popup_hover_color, window_m);
    let v = b.expand(v, window_x);
    let e = b.spawn(v);
    b.style("embedded_unfocused_border", "Window", e);

    b.font("title_font", "Window", none);
    b.font_size("title_font_size", "Window", -1);
    b.color("title_color", "Window", control_font_color);
    b.color("title_outline_modulate", "Window", BLACK);
    b.constant("title_outline_size", "Window", 0);
    b.constant("title_height", "Window", b.t(36.0));
    b.constant("resize_margin", "Window", b.r(4.0));

    b.icon("close", "Window", "close");
    b.icon("close_pressed", "Window", "close_hl");
    b.constant("close_h_offset", "Window", b.t(18.0));
    b.constant("close_v_offset", "Window", b.t(24.0));

    // Dialogs: the margins are scaled twice.
    let m8 = (8.0 * s).round();
    let v = b.flat(style_popup_color, [m8; 4], 0, true, 0);
    let e = b.spawn(v);
    b.style("panel", "AcceptDialog", e);
    b.constant("buttons_separation", "AcceptDialog", b.r(10.0));

    // File Dialog
    b.constant("thumbnail_size", "FileDialog", 64);
    for (item, icon) in [
        ("load", "load"),
        ("save", "save"),
        ("clear", "clear"),
        ("parent_folder", "folder_up"),
        ("back_folder", "arrow_left"),
        ("forward_folder", "arrow_right"),
        ("reload", "reload"),
        ("favorite", "favorite"),
        ("toggle_hidden", "visibility_visible"),
        ("toggle_filename_filter", "toggle_filename_filter"),
        ("folder", "folder"),
        ("file", "file"),
        ("thumbnail_mode", "file_mode_thumbnail"),
        ("list_mode", "file_mode_list"),
        ("create_folder", "folder_create"),
        ("sort", "sort"),
        ("favorite_up", "move_up"),
        ("favorite_down", "move_down"),
        ("file_thumbnail", "file_thumbnail"),
        ("folder_thumbnail", "folder_thumbnail"),
    ] {
        b.icon(item, "FileDialog", icon);
    }
    for item in [
        "menu_copy_path",
        "menu_delete",
        "menu_new_folder",
        "menu_refresh",
        "menu_show_in_file_manager",
        "menu_open_bundle",
    ] {
        b.texture(item, "FileDialog", empty_icon);
    }
    b.color("folder_icon_color", "FileDialog", WHITE);
    b.color("file_icon_color", "FileDialog", WHITE);
    b.color("file_disabled_color", "FileDialog", [1.0, 1.0, 1.0, 0.25]);

    // Popup
    let v = b.fl(style_normal_color);
    let e = b.spawn(v);
    b.style("panel", "PopupPanel", e);

    // PopupDialog
    let v = b.fl(style_normal_color);
    let e = b.spawn(v);
    b.style("panel", "PopupDialog", e);

    // PopupMenu: the separators' margins and the panel's border are not scaled.
    let separator_horizontal_v = UiStyleBoxLine {
        thickness: s.round() as i32,
        color: style_separator_color,
        content_margins: [DEFAULT_MARGIN, 0.0, DEFAULT_MARGIN, 0.0],
        ..UiStyleBoxLine::default()
    };
    let separator_horizontal = b.spawn(separator_horizontal_v);
    let separator_vertical = b.spawn(UiStyleBoxLine {
        vertical: true,
        content_margins: [0.0, DEFAULT_MARGIN, 0.0, DEFAULT_MARGIN],
        ..separator_horizontal_v
    });

    let mut v = b.fl(style_popup_color);
    v.border_widths = [2; 4];
    v.border_color = style_popup_border_color;
    let style_popup_panel = b.spawn(v);

    b.style("panel", "PopupMenu", style_popup_panel);
    let v = b.fl(style_popup_hover_color);
    let e = b.spawn(v);
    b.style("hover", "PopupMenu", e);
    b.style("separator", "PopupMenu", separator_horizontal);
    b.style("labeled_separator_left", "PopupMenu", separator_horizontal);
    b.style("labeled_separator_right", "PopupMenu", separator_horizontal);

    for icon in [
        "checked",
        "checked_disabled",
        "unchecked",
        "unchecked_disabled",
        "radio_checked",
        "radio_checked_disabled",
        "radio_unchecked",
        "radio_unchecked_disabled",
    ] {
        b.icon(icon, "PopupMenu", icon);
    }
    b.icon("submenu", "PopupMenu", "popup_menu_arrow_right");
    b.icon("submenu_mirrored", "PopupMenu", "popup_menu_arrow_left");
    b.icon("search", "PopupMenu", "search");

    b.font("font", "PopupMenu", none);
    b.font("font_separator", "PopupMenu", none);
    b.font_size("font_size", "PopupMenu", -1);
    b.font_size("font_separator_size", "PopupMenu", -1);

    b.color("font_color", "PopupMenu", control_font_color);
    b.color("font_accelerator_color", "PopupMenu", [0.7, 0.7, 0.7, 0.8]);
    b.color("font_disabled_color", "PopupMenu", [0.4, 0.4, 0.4, 0.8]);
    b.color("font_hover_color", "PopupMenu", control_font_color);
    b.color("font_separator_color", "PopupMenu", control_font_color);
    b.color("font_outline_color", "PopupMenu", BLACK);
    b.color("font_separator_outline_color", "PopupMenu", BLACK);

    b.constant("indent", "PopupMenu", b.r(10.0));
    b.constant("h_separation", "PopupMenu", b.r(4.0));
    b.constant("v_separation", "PopupMenu", b.r(4.0));
    b.constant("search_bar_separation", "PopupMenu", b.r(4.0));
    b.constant("outline_size", "PopupMenu", 0);
    b.constant("separator_outline_size", "PopupMenu", 0);
    b.constant("item_start_padding", "PopupMenu", b.r(2.0));
    b.constant("item_end_padding", "PopupMenu", b.r(2.0));
    b.constant("icon_max_width", "PopupMenu", 0);
    b.constant("gutter_compact", "PopupMenu", 1);

    // GraphNode
    let mut graphnode_normal_v = b.flm(style_normal_color, [18.0, 12.0, 18.0, 12.0]);
    graphnode_normal_v.border_color = [0.325, 0.325, 0.325, 0.6];
    let graphnode_normal = b.spawn(graphnode_normal_v);
    let graphnode_selected = b.spawn(UiStyleBoxFlat {
        border_color: [0.625, 0.625, 0.625, 0.6],
        ..graphnode_normal_v
    });

    // `lightened(0.3)`.
    let lightened = std::array::from_fn(|i| {
        let c: f32 = style_normal_color[i];
        if i == 3 { c } else { c + (1.0 - c) * 0.3 }
    });
    let v = b.flm(lightened, m4);
    let graphn_sb_titlebar = b.spawn(v);
    let graphn_sb_titlebar_selected = b.spawn(UiStyleBoxFlat {
        bg_color: [1.0, 0.625, 0.625, 0.6],
        ..graphnode_normal_v
    });
    let v = b.empty(m0);
    let graphnode_slot = b.spawn(v);

    b.style("panel", "GraphNode", graphnode_normal);
    b.style("panel_selected", "GraphNode", graphnode_selected);
    b.style("panel_focus", "GraphNode", focus);
    b.style("titlebar", "GraphNode", graphn_sb_titlebar);
    b.style(
        "titlebar_selected",
        "GraphNode",
        graphn_sb_titlebar_selected,
    );
    b.style("slot", "GraphNode", graphnode_slot);
    b.style("slot_selected", "GraphNode", focus);
    b.icon("port", "GraphNode", "graph_port");
    b.icon("resizer", "GraphNode", "resizer_se");
    b.color("resizer_color", "GraphNode", control_font_color);
    b.constant("separation", "GraphNode", b.r(2.0));
    b.constant("port_h_offset", "GraphNode", 0);

    // GraphNodes's title Label.
    b.variation("GraphNodeTitleLabel", "Label");

    let v = b.empty(m0);
    let e = b.spawn(v);
    b.style("normal", "GraphNodeTitleLabel", e);
    b.font("font", "GraphNodeTitleLabel", none);
    b.font_size("font_size", "GraphNodeTitleLabel", -1);
    b.color("font_color", "GraphNodeTitleLabel", control_font_color);
    b.color("font_shadow_color", "GraphNodeTitleLabel", [0.0; 4]);
    b.color("font_outline_color", "GraphNodeTitleLabel", BLACK);
    b.constant("shadow_offset_x", "GraphNodeTitleLabel", b.r(1.0));
    b.constant("shadow_offset_y", "GraphNodeTitleLabel", b.r(1.0));
    b.constant("outline_size", "GraphNodeTitleLabel", 0);
    b.constant("shadow_outline_size", "GraphNodeTitleLabel", b.r(1.0));
    b.constant("line_spacing", "GraphNodeTitleLabel", b.r(3.0));

    // GraphFrame: the top expand margin is not rounded.
    let mut graphframe_v = b.flat(style_pressed_color, [18.0, 12.0, 18.0, 12.0], 3, true, 2);
    graphframe_v.expand_margins[SIDE_TOP] = 38.0 * s;
    graphframe_v.border_color = style_pressed_color;
    let graphframe_sb = b.spawn(graphframe_v);
    let graphframe_sb_selected = b.spawn(UiStyleBoxFlat {
        border_color: style_hover_color,
        ..graphframe_v
    });

    b.style("panel", "GraphFrame", graphframe_sb);
    b.style("panel_selected", "GraphFrame", graphframe_sb_selected);
    for item in ["titlebar", "titlebar_selected"] {
        let v = b.empty(m4);
        let e = b.spawn(v);
        b.style(item, "GraphFrame", e);
    }
    b.icon("resizer", "GraphFrame", "resizer_se");
    b.color("resizer_color", "GraphFrame", control_font_color);

    // GraphFrame's title Label: offsets and spacing truncated.
    b.variation("GraphFrameTitleLabel", "Label");

    let e = b.spawn(UiStyleBoxEmpty::default());
    b.style("normal", "GraphFrameTitleLabel", e);
    b.font_size("font_size", "GraphFrameTitleLabel", 22);
    b.color("font_color", "GraphFrameTitleLabel", WHITE);
    b.color("font_shadow_color", "GraphFrameTitleLabel", [0.0; 4]);
    b.color("font_outline_color", "GraphFrameTitleLabel", WHITE);
    b.constant("shadow_offset_x", "GraphFrameTitleLabel", b.t(1.0));
    b.constant("shadow_offset_y", "GraphFrameTitleLabel", b.t(1.0));
    b.constant("outline_size", "GraphFrameTitleLabel", 0);
    b.constant("shadow_outline_size", "GraphFrameTitleLabel", b.t(1.0));
    b.constant("line_spacing", "GraphFrameTitleLabel", b.t(3.0));

    // Tree
    let v = b.flm(style_normal_color, [4.0, 4.0, 4.0, 5.0]);
    let e = b.spawn(v);
    b.style("panel", "Tree", e);
    b.style("focus", "Tree", focus);
    for (item, c) in [
        ("hovered", [1.0, 1.0, 1.0, 0.07]),
        ("hovered_dimmed", [1.0, 1.0, 1.0, 0.03]),
        ("hovered_selected", style_hover_selected_color),
        ("hovered_selected_focus", style_hover_selected_color),
        ("selected", style_selected_color),
        ("selected_focus", style_selected_color),
    ] {
        let v = b.fl(c);
        let e = b.spawn(v);
        b.style(item, "Tree", e);
    }
    b.style("cursor", "Tree", focus);
    b.style("cursor_unfocused", "Tree", focus);
    // Godot sets `button_hover` twice: this box is replaced below.
    let v = b.fl([1.0, 1.0, 1.0, 0.07]);
    let e = b.spawn(v);
    b.style("button_hover", "Tree", e);
    b.style("button_pressed", "Tree", button_pressed);
    b.style("button_hover", "Tree", button_hover);
    for (item, c) in [
        ("title_button_normal", style_pressed_color),
        ("title_button_pressed", style_hover_color),
        ("title_button_hover", style_normal_color),
    ] {
        let v = b.flm(c, m4);
        let e = b.spawn(v);
        b.style(item, "Tree", e);
    }
    b.style("custom_button", "Tree", button_normal);
    b.style("custom_button_pressed", "Tree", button_pressed);
    b.style("custom_button_hover", "Tree", button_hover);

    for (item, icon) in [
        ("checked", "checked"),
        ("checked_disabled", "checked_disabled"),
        ("unchecked", "unchecked"),
        ("unchecked_disabled", "unchecked_disabled"),
        ("indeterminate", "indeterminate"),
        ("indeterminate_disabled", "indeterminate_disabled"),
        ("updown", "updown"),
        ("select_arrow", "option_button_arrow"),
        ("arrow", "arrow_down"),
        ("arrow_collapsed", "arrow_right"),
        ("arrow_collapsed_mirrored", "arrow_left"),
        ("scroll_hint", "scroll_hint_vertical"),
    ] {
        b.icon(item, "Tree", icon);
    }

    b.font("title_button_font", "Tree", none);
    b.font("font", "Tree", none);
    b.font_size("font_size", "Tree", -1);
    b.font_size("title_button_font_size", "Tree", -1);

    b.color("title_button_color", "Tree", control_font_color);
    b.color("font_color", "Tree", control_font_low_color);
    b.color("font_hovered_color", "Tree", control_font_hover_color);
    b.color("font_hovered_dimmed_color", "Tree", control_font_color);
    b.color(
        "font_hovered_selected_color",
        "Tree",
        control_font_pressed_color,
    );
    b.color("font_selected_color", "Tree", control_font_pressed_color);
    b.color("font_disabled_color", "Tree", control_font_disabled_color);
    b.color("font_outline_color", "Tree", BLACK);
    b.color("guide_color", "Tree", [0.7, 0.7, 0.7, 0.25]);
    b.color("drop_on_item_color", "Tree", WHITE);
    b.color("drop_position_color", "Tree", WHITE);
    b.color("relationship_line_color", "Tree", rgb(0.27, 0.27, 0.27));
    b.color("parent_hl_line_color", "Tree", rgb(0.27, 0.27, 0.27));
    b.color("children_hl_line_color", "Tree", rgb(0.27, 0.27, 0.27));
    b.color(
        "custom_button_font_highlight",
        "Tree",
        control_font_hover_color,
    );
    b.color("scroll_hint_color", "Tree", BLACK);

    for (item, v) in [
        ("h_separation", b.r(4.0)),
        ("v_separation", b.r(4.0)),
        ("item_margin", b.r(16.0)),
        ("inner_item_margin_bottom", 0),
        ("inner_item_margin_left", 0),
        ("inner_item_margin_right", 0),
        ("inner_item_margin_top", 0),
        ("check_h_separation", b.r(4.0)),
        ("icon_h_separation", b.r(4.0)),
        ("button_margin", b.r(4.0)),
        ("draw_relationship_lines", 0),
        ("relationship_line_width", 1),
        ("parent_hl_line_width", 1),
        ("children_hl_line_width", 1),
        ("parent_hl_line_margin", 0),
        ("draw_guides", 1),
        ("dragging_unfold_wait_msec", 500),
        ("scroll_border", b.r(4.0)),
        ("scroll_speed", 12),
        ("outline_size", 0),
        ("icon_max_width", 0),
        ("scrollbar_margin_left", -1),
        ("scrollbar_margin_top", -1),
        ("scrollbar_margin_right", -1),
        ("scrollbar_margin_bottom", -1),
        ("scrollbar_h_separation", b.r(4.0)),
        ("scrollbar_v_separation", b.r(4.0)),
    ] {
        b.constant(item, "Tree", v);
    }

    // ItemList
    let v = b.fl(style_normal_color);
    let e = b.spawn(v);
    b.style("panel", "ItemList", e);
    b.style("focus", "ItemList", focus);
    b.constant("h_separation", "ItemList", b.r(4.0));
    b.constant("v_separation", "ItemList", b.r(4.0));
    b.constant("icon_margin", "ItemList", b.r(4.0));
    b.constant("line_separation", "ItemList", b.r(2.0));

    b.font("font", "ItemList", none);
    b.font_size("font_size", "ItemList", -1);

    b.color("font_color", "ItemList", control_font_lower_color);
    b.color("font_hovered_color", "ItemList", control_font_hover_color);
    b.color(
        "font_hovered_selected_color",
        "ItemList",
        control_font_pressed_color,
    );
    b.color(
        "font_selected_color",
        "ItemList",
        control_font_pressed_color,
    );
    b.color("font_outline_color", "ItemList", BLACK);
    b.color("guide_color", "ItemList", [0.7, 0.7, 0.7, 0.25]);
    b.color("scroll_hint_color", "ItemList", BLACK);
    for (item, c) in [
        ("hovered", [1.0, 1.0, 1.0, 0.07]),
        ("hovered_selected", style_hover_selected_color),
        ("hovered_selected_focus", style_hover_selected_color),
        ("selected", style_selected_color),
        ("selected_focus", style_selected_color),
    ] {
        let v = b.fl(c);
        let e = b.spawn(v);
        b.style(item, "ItemList", e);
    }
    b.style("cursor", "ItemList", focus);
    b.style("cursor_unfocused", "ItemList", focus);
    b.icon("scroll_hint", "ItemList", "scroll_hint_vertical");

    b.constant("outline_size", "ItemList", 0);

    // TabContainer
    let tab_m = [10.0, 4.0, 10.0, 4.0];
    let mut v = b.flat(style_normal_color, tab_m, 0, true, 0);
    v.border_widths[SIDE_TOP] = b.r(2.0);
    v.border_color = style_focus_color;
    let style_tab_selected = b.spawn(v);
    let mut unselected_v = b.flat(style_pressed_color, tab_m, 0, true, 0);
    unselected_v.border_widths[SIDE_LEFT] = s.round() as i32;
    unselected_v.border_widths[SIDE_RIGHT] = s.round() as i32;
    unselected_v.border_color = style_popup_border_color;
    let style_tab_unselected = b.spawn(unselected_v);
    let style_tab_disabled = b.spawn(UiStyleBoxFlat {
        bg_color: style_disabled_color,
        ..unselected_v
    });
    let style_tab_hovered = b.spawn(UiStyleBoxFlat {
        bg_color: [0.1, 0.1, 0.1, 0.3],
        ..unselected_v
    });
    let style_tab_focus = b.spawn(focus_v);

    for ty in ["TabContainer", "TabBar"] {
        b.style("tab_selected", ty, style_tab_selected);
        b.style("tab_hovered", ty, style_tab_hovered);
        b.style("tab_unselected", ty, style_tab_unselected);
        b.style("tab_disabled", ty, style_tab_disabled);
        b.style("tab_focus", ty, style_tab_focus);
    }
    let v = b.flm(style_normal_color, m0);
    let e = b.spawn(v);
    b.style("panel", "TabContainer", e);
    let v = b.empty(m0);
    let e = b.spawn(v);
    b.style("tabbar_background", "TabContainer", e);

    b.icon("menu", "TabContainer", "tabs_menu");
    b.icon("menu_highlight", "TabContainer", "tabs_menu_hl");
    b.style("button_pressed", "TabBar", button_pressed);
    b.style("button_highlight", "TabBar", button_normal);
    b.icon("close", "TabBar", "close");

    for ty in ["TabContainer", "TabBar"] {
        b.icon("increment", ty, "scroll_button_right");
        b.icon("increment_highlight", ty, "scroll_button_right_hl");
        b.icon("decrement", ty, "scroll_button_left");
        b.icon("decrement_highlight", ty, "scroll_button_left_hl");
        b.icon("drop_mark", ty, "tabs_drop_mark");

        b.font("font", ty, none);
        b.font_size("font_size", ty, -1);

        b.color("font_selected_color", ty, control_font_hover_color);
        b.color("font_hovered_color", ty, control_font_hover_color);
        b.color("font_unselected_color", ty, control_font_low_color);
        b.color("font_disabled_color", ty, control_font_disabled_color);
        b.color("font_outline_color", ty, BLACK);
        b.color("drop_mark_color", ty, WHITE);

        b.color("icon_selected_color", ty, WHITE);
        b.color("icon_hovered_color", ty, WHITE);
        b.color("icon_unselected_color", ty, WHITE);
        b.color("icon_disabled_color", ty, WHITE);

        b.constant("icon_max_width", ty, 0);
        b.constant("outline_size", ty, 0);
    }
    b.constant("side_margin", "TabContainer", b.r(8.0));
    b.constant("icon_separation", "TabContainer", b.r(4.0));
    b.constant("h_separation", "TabBar", b.r(4.0));
    b.constant("hover_switch_wait_msec", "TabBar", 500);

    // Separators
    b.style("separator", "HSeparator", separator_horizontal);
    b.style("separator", "VSeparator", separator_vertical);

    b.icon("close", "Icons", "close");

    b.constant("separation", "HSeparator", b.r(4.0));
    b.constant("separation", "VSeparator", b.r(4.0));

    // ColorPicker
    let mut v = b.flat(style_focus_color, m4, DEFAULT_CORNER_RADIUS, false, 2);
    v.corner_radii = [b.r(256.0); 4];
    v.corner_detail = b.r(32.0).clamp(1, 20);
    let focus_circle = b.spawn(v);

    b.constant("margin", "ColorPicker", b.r(4.0));
    b.constant("sv_width", "ColorPicker", b.r(256.0));
    b.constant("sv_height", "ColorPicker", b.r(256.0));
    b.constant("h_width", "ColorPicker", b.r(30.0));
    b.constant("label_width", "ColorPicker", b.r(10.0));
    b.constant("center_slider_grabbers", "ColorPicker", 1);

    b.style("sample_focus", "ColorPicker", focus);
    b.style("picker_focus_rectangle", "ColorPicker", focus);
    b.style("picker_focus_circle", "ColorPicker", focus_circle);
    b.color(
        "focused_not_editing_cursor_color",
        "ColorPicker",
        [1.0, 1.0, 1.0, 0.275],
    );

    for (item, icon) in [
        ("menu_option", "tabs_menu_hl"),
        ("folded_arrow", "arrow_right"),
        ("expanded_arrow", "arrow_down"),
        ("screen_picker", "color_picker_pipette"),
        ("shape_circle", "picker_shape_circle"),
        ("shape_rect", "picker_shape_rectangle"),
        ("shape_rect_wheel", "picker_shape_rectangle_wheel"),
        ("add_preset", "add"),
        ("sample_bg", "mini_checkerboard"),
        ("sample_revert", "reload"),
        ("overbright_indicator", "color_picker_overbright"),
        ("bar_arrow", "color_picker_bar_arrow"),
        ("picker_cursor", "color_picker_cursor"),
        ("picker_cursor_bg", "color_picker_cursor_bg"),
        ("color_script", "script"),
        ("color_copy", "action_copy"),
    ] {
        b.icon(item, "ColorPicker", icon);
    }

    let hue = hue_texture(b.w);
    b.w.attach(hue, b.theme, None).unwrap();
    b.texture("color_hue", "ColorPicker", hue);

    // ColorPickerButton
    b.icon("bg", "ColorPickerButton", "mini_checkerboard");
    b.style("normal", "ColorPickerButton", button_normal);
    b.style("pressed", "ColorPickerButton", button_pressed);
    b.style("hover", "ColorPickerButton", button_hover);
    b.style("disabled", "ColorPickerButton", button_disabled);
    b.style("focus", "ColorPickerButton", focus);

    b.font("font", "ColorPickerButton", none);
    b.font_size("font_size", "ColorPickerButton", -1);

    b.color("font_color", "ColorPickerButton", WHITE);
    b.color(
        "font_pressed_color",
        "ColorPickerButton",
        rgb(0.8, 0.8, 0.8),
    );
    b.color("font_hover_color", "ColorPickerButton", WHITE);
    b.color("font_focus_color", "ColorPickerButton", WHITE);
    b.color(
        "font_disabled_color",
        "ColorPickerButton",
        [0.9, 0.9, 0.9, 0.3],
    );
    b.color("font_outline_color", "ColorPickerButton", BLACK);

    b.constant("h_separation", "ColorPickerButton", b.r(4.0));
    b.constant("outline_size", "ColorPickerButton", 0);

    // ColorPresetButton
    let mut v = b.flm(WHITE, [2.0; 4]);
    v.corner_radii = [b.r(2.0); 4];
    v.corner_detail = b.r(2.0).clamp(1, 20);
    v.anti_aliasing = false;
    let preset_sb = b.spawn(v);

    b.style("preset_fg", "ColorPresetButton", preset_sb);
    b.style("preset_focus", "ColorPresetButton", focus);
    b.icon("preset_bg", "ColorPresetButton", "mini_checkerboard");
    b.icon(
        "overbright_indicator",
        "ColorPresetButton",
        "color_picker_overbright",
    );

    // TooltipPanel + TooltipLabel
    b.variation("TooltipPanel", "PopupPanel");
    let m = [2.0 * DEFAULT_MARGIN, 0.5 * DEFAULT_MARGIN];
    let v = b.flm([0.0, 0.0, 0.0, 0.5], [m[0], m[1], m[0], m[1]]);
    let e = b.spawn(v);
    b.style("panel", "TooltipPanel", e);

    b.variation("TooltipLabel", "Label");
    b.font_size("font_size", "TooltipLabel", -1);
    b.font("font", "TooltipLabel", none);

    b.color("font_color", "TooltipLabel", control_font_color);
    b.color("font_shadow_color", "TooltipLabel", [0.0; 4]);
    b.color("font_outline_color", "TooltipLabel", BLACK);

    b.constant("shadow_offset_x", "TooltipLabel", 1);
    b.constant("shadow_offset_y", "TooltipLabel", 1);
    b.constant("outline_size", "TooltipLabel", 0);

    // RichTextLabel
    b.style("focus", "RichTextLabel", focus);
    let v = b.empty(m0);
    let e = b.spawn(v);
    b.style("normal", "RichTextLabel", e);

    let solid = crate::draw::spawn_texture(b.w, 2, 2, vec![255; 16]);
    b.w.attach(solid, b.theme, None).unwrap();
    b.texture("horizontal_rule", "RichTextLabel", solid);

    b.font("normal_font", "RichTextLabel", none);
    b.font("bold_font", "RichTextLabel", Some(bold_font));
    b.font("italics_font", "RichTextLabel", Some(italics_font));
    b.font(
        "bold_italics_font",
        "RichTextLabel",
        Some(bold_italics_font),
    );
    b.font("mono_font", "RichTextLabel", none);
    for item in [
        "normal_font_size",
        "bold_font_size",
        "italics_font_size",
        "bold_italics_font_size",
        "mono_font_size",
    ] {
        b.font_size(item, "RichTextLabel", -1);
    }

    b.color("default_color", "RichTextLabel", WHITE);
    b.color("font_selected_color", "RichTextLabel", [0.0; 4]);
    b.color("selection_color", "RichTextLabel", [0.1, 0.1, 1.0, 0.8]);

    b.color("font_shadow_color", "RichTextLabel", [0.0; 4]);

    b.color("font_outline_color", "RichTextLabel", BLACK);

    b.constant("shadow_offset_x", "RichTextLabel", b.r(1.0));
    b.constant("shadow_offset_y", "RichTextLabel", b.r(1.0));
    b.constant("shadow_outline_size", "RichTextLabel", b.r(1.0));

    b.constant("line_separation", "RichTextLabel", 0);
    b.constant("paragraph_separation", "RichTextLabel", 0);
    b.constant("table_h_separation", "RichTextLabel", b.r(3.0));
    b.constant("table_v_separation", "RichTextLabel", b.r(3.0));

    b.constant("outline_size", "RichTextLabel", 0);

    b.color("table_odd_row_bg", "RichTextLabel", [0.0; 4]);
    b.color("table_even_row_bg", "RichTextLabel", [0.0; 4]);
    b.color("table_border", "RichTextLabel", [0.0; 4]);

    b.constant("text_highlight_h_padding", "RichTextLabel", b.r(3.0));
    b.constant("text_highlight_v_padding", "RichTextLabel", b.r(3.0));

    b.constant("underline_alpha", "RichTextLabel", 50);
    b.constant("strikethrough_alpha", "RichTextLabel", 50);

    // Containers
    b.color(
        "touch_dragger_color",
        "SplitContainer",
        [1.0, 1.0, 1.0, 0.3],
    );
    b.color("touch_dragger_pressed_color", "SplitContainer", WHITE);
    b.color(
        "touch_dragger_hover_color",
        "SplitContainer",
        [1.0, 1.0, 1.0, 0.6],
    );

    b.icon("h_touch_dragger", "SplitContainer", "h_dragger");
    b.icon("v_touch_dragger", "SplitContainer", "v_dragger");
    b.icon("touch_dragger", "VSplitContainer", "v_dragger");
    b.icon("touch_dragger", "HSplitContainer", "h_dragger");
    b.icon("h_grabber", "SplitContainer", "hsplitter");
    b.icon("v_grabber", "SplitContainer", "vsplitter");
    b.icon("grabber", "VSplitContainer", "vsplitter");
    b.icon("grabber", "HSplitContainer", "hsplitter");

    for ty in ["BoxContainer", "HBoxContainer", "VBoxContainer"] {
        b.constant("separation", ty, b.r(4.0));
    }
    for side in ["left", "top", "right", "bottom"] {
        b.constant(&format!("margin_{side}"), "MarginContainer", 0);
    }
    b.constant("h_separation", "GridContainer", b.r(4.0));
    b.constant("v_separation", "GridContainer", b.r(4.0));
    for ty in ["SplitContainer", "HSplitContainer", "VSplitContainer"] {
        b.constant("separation", ty, b.r(12.0));
        b.constant("minimum_grab_thickness", ty, b.r(6.0));
        b.constant("autohide", ty, 1);
    }
    for ty in ["FlowContainer", "HFlowContainer", "VFlowContainer"] {
        b.constant("h_separation", ty, b.r(4.0));
        b.constant("v_separation", ty, b.r(4.0));
    }

    let v = b.flm(style_normal_color, m0);
    let e = b.spawn(v);
    b.style("panel", "PanelContainer", e);
    for ty in ["SplitContainer", "VSplitContainer", "HSplitContainer"] {
        let v = b.empty(m0);
        let e = b.spawn(v);
        b.style("split_bar_background", ty, e);
    }

    for (item, icon) in [
        ("zoom_out", "zoom_less"),
        ("zoom_in", "zoom_more"),
        ("zoom_reset", "zoom_reset"),
        ("grid_toggle", "grid_toggle"),
        ("minimap_toggle", "grid_minimap"),
        ("snapping_toggle", "grid_snap"),
        ("layout", "grid_layout"),
    ] {
        b.icon(item, "GraphEdit", icon);
    }

    let v = b.flm(style_normal_color, [4.0, 4.0, 4.0, 5.0]);
    let e = b.spawn(v);
    b.style("panel", "GraphEdit", e);
    b.style("panel_focus", "GraphEdit", focus);

    let v = b.flm([0.24, 0.24, 0.24, 0.6], [4.0, 2.0, 4.0, 2.0]);
    let e = b.spawn(v);
    b.style("menu_panel", "GraphEdit", e);

    b.color("grid_minor", "GraphEdit", [1.0, 1.0, 1.0, 0.05]);
    b.color("grid_major", "GraphEdit", [1.0, 1.0, 1.0, 0.2]);
    b.color("selection_fill", "GraphEdit", [1.0, 1.0, 1.0, 0.3]);
    b.color("selection_stroke", "GraphEdit", [1.0, 1.0, 1.0, 0.8]);
    b.color("activity", "GraphEdit", WHITE);
    b.color(
        "connection_hover_tint_color",
        "GraphEdit",
        [0.0, 0.0, 0.0, 0.3],
    );
    b.constant("connection_hover_thickness", "GraphEdit", 0);
    b.color(
        "connection_valid_target_tint_color",
        "GraphEdit",
        [1.0, 1.0, 1.0, 0.4],
    );
    b.color("connection_rim_color", "GraphEdit", style_normal_color);

    // Corners: top-left, top-right, bottom-right, bottom-left.
    let mut v = b.fl(style_pressed_color);
    v.corner_radii[2] = 0;
    v.corner_radii[3] = 0;
    let e = b.spawn(v);
    b.style("title_panel", "FoldableContainer", e);
    let mut v = b.fl(style_hover_color);
    v.corner_radii[2] = 0;
    v.corner_radii[3] = 0;
    let e = b.spawn(v);
    b.style("title_hover_panel", "FoldableContainer", e);
    let v = b.fl(style_pressed_color);
    let e = b.spawn(v);
    b.style("title_collapsed_panel", "FoldableContainer", e);
    let v = b.fl(style_hover_color);
    let e = b.spawn(v);
    b.style("title_collapsed_hover_panel", "FoldableContainer", e);
    // Its content margins are not scaled.
    let mut v = b.fl(style_normal_color);
    v.content_margins = [DEFAULT_MARGIN; 4];
    v.corner_radii[0] = 0;
    v.corner_radii[1] = 0;
    let e = b.spawn(v);
    b.style("panel", "FoldableContainer", e);
    let v = b.flat(style_focus_color, m4, DEFAULT_CORNER_RADIUS, false, 2);
    let e = b.spawn(v);
    b.style("focus", "FoldableContainer", e);

    b.font("font", "FoldableContainer", none);
    b.font_size("font_size", "FoldableContainer", DEFAULT_FONT_SIZE as i32);

    b.color("font_color", "FoldableContainer", control_font_color);
    b.color(
        "hover_font_color",
        "FoldableContainer",
        control_font_hover_color,
    );
    b.color(
        "collapsed_font_color",
        "FoldableContainer",
        control_font_pressed_color,
    );
    b.color("font_outline_color", "FoldableContainer", WHITE);

    b.icon("expanded_arrow", "FoldableContainer", "arrow_down");
    b.icon("expanded_arrow_mirrored", "FoldableContainer", "arrow_up");
    b.icon("folded_arrow", "FoldableContainer", "arrow_right");
    b.icon("folded_arrow_mirrored", "FoldableContainer", "arrow_left");

    b.constant("outline_size", "FoldableContainer", 0);
    b.constant("h_separation", "FoldableContainer", b.r(2.0));

    // Visual Node Ports
    b.constant("port_hotzone_inner_extent", "GraphEdit", b.t(22.0));
    b.constant("port_hotzone_outer_extent", "GraphEdit", b.t(26.0));

    let v = b.flm(rgb(0.24, 0.24, 0.24), m0);
    let e = b.spawn(v);
    b.style("panel", "GraphEditMinimap", e);
    let mut v = b.flat([0.65, 0.65, 0.65, 0.2], m0, 0, true, 0);
    v.border_color = [0.65, 0.65, 0.65, 0.45];
    v.border_widths = [1; 4];
    let e = b.spawn(v);
    b.style("camera", "GraphEditMinimap", e);
    let v = b.flat(WHITE, m0, 2, true, 0);
    let e = b.spawn(v);
    b.style("node", "GraphEditMinimap", e);

    b.icon("resizer", "GraphEditMinimap", "resizer_nw");
    b.color("resizer_color", "GraphEditMinimap", [1.0, 1.0, 1.0, 0.85]);
}

/// The colour picker's hue bar: 800 × 6 texels from red through the hues back to red.
fn hue_texture(registry: &mut Registry) -> Entity {
    let (w, h) = (800u32, 6u32);
    let stops = [
        rgb(1.0, 0.0, 0.0),
        rgb(1.0, 1.0, 0.0),
        rgb(0.0, 1.0, 0.0),
        rgb(0.0, 1.0, 1.0),
        rgb(0.0, 0.0, 1.0),
        rgb(1.0, 0.0, 1.0),
        rgb(1.0, 0.0, 0.0),
    ];
    let mut row = Vec::with_capacity(w as usize * 4);
    for x in 0..w {
        let at = x as f32 / (w - 1) as f32 * 6.0;
        let i = (at.floor() as usize).min(5);
        let t = at - i as f32;
        let c: Color = std::array::from_fn(|k| stops[i][k] + (stops[i + 1][k] - stops[i][k]) * t);
        row.extend(c.map(|v| (v * 255.0).round() as u8));
    }
    let pixels = row.repeat(h as usize);
    let e = registry.spawn((UiTexture {
        width: w,
        height: h,
    },));
    let id = registry.register_blob(PIXELS_BLOB);
    registry.set_blob(e, id, pixels);
    e
}
