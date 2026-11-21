//! The default theme: Godot's `fill_default_theme`, value for value, built into the singleton
//! theme entity `luna.ui.default_theme` at the theme scale (`UiSettings::theme_scale`, clamped
//! to 0.5–8). Godot's scale quirks are kept: some values are not scaled, some truncated rather
//! than rounded.
//!
//! The style boxes, icons and fonts it makes are children of the theme entity: rebuilding the
//! theme (a new scale or default font) despawns and remakes them. Icons are texture entities
//! with an `svg` blob, rasterised when first drawn.

use std::collections::{BTreeMap, HashMap};

use luna_ecs::{Component, Entity, Registry};

use super::icons::ICONS;
use super::stylebox::*;
use super::theme::*;
use crate::draw::{SVG_BLOB, UiTexture};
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
    let control_font_hover_color = rgb(0.95, 0.95, 0.95);
    let control_font_focus_color = rgb(0.95, 0.95, 0.95);
    let control_font_disabled_color = mul(control_font_color, [1.0, 1.0, 1.0, 0.5]);
    let control_font_placeholder_color = [0.875, 0.875, 0.875, 0.6];
    let control_font_pressed_color = rgb(1.0, 1.0, 1.0);
    let control_selection_color = rgb(0.5, 0.5, 0.5);

    // StyleBox colors
    let style_normal_color = [0.1, 0.1, 0.1, 0.6];
    let style_hover_color = [0.225, 0.225, 0.225, 0.6];
    let style_pressed_color = [0.0, 0.0, 0.0, 0.6];
    let style_disabled_color = [0.1, 0.1, 0.1, 0.3];
    let style_focus_color = [1.0, 1.0, 1.0, 0.75];
    let style_popup_color = [0.25, 0.25, 0.25, 1.0];
    let style_popup_border_color = [0.175, 0.175, 0.175, 1.0];
    let style_popup_hover_color = [0.4, 0.4, 0.4, 1.0];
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

    // Popup
    let v = b.fl(style_normal_color);
    let e = b.spawn(v);
    b.style("panel", "PopupPanel", e);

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

    // Separators
    b.style("separator", "HSeparator", separator_horizontal);
    b.style("separator", "VSeparator", separator_vertical);

    b.icon("close", "Icons", "close");

    b.constant("separation", "HSeparator", b.r(4.0));
    b.constant("separation", "VSeparator", b.r(4.0));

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
    for ty in ["BoxContainer", "HBoxContainer", "VBoxContainer"] {
        b.constant("separation", ty, b.r(4.0));
    }
    for side in ["left", "top", "right", "bottom"] {
        b.constant(&format!("margin_{side}"), "MarginContainer", 0);
    }
    b.constant("h_separation", "GridContainer", b.r(4.0));
    b.constant("v_separation", "GridContainer", b.r(4.0));
    for ty in ["FlowContainer", "HFlowContainer", "VFlowContainer"] {
        b.constant("h_separation", ty, b.r(4.0));
        b.constant("v_separation", ty, b.r(4.0));
    }

    let v = b.flm(style_normal_color, m0);
    let e = b.spawn(v);
    b.style("panel", "PanelContainer", e);
}
