//! What text buttons look like (Godot's Button, CheckBox, CheckButton and LinkButton): their
//! content minimum, and the style box, focus box, icon, check indicator and underline they
//! draw. Their text is a label's (`UiLabel` and the `text` blob, shaped and drawn by the label
//! code) placed where the button puts it, in the colour of its draw mode.

use luna_ecs::{Entity, Registry, component};

use super::button::{self, *};
use super::label::{GlyphDraw, Inset, Kept, Lines, draws_kept};
use crate::draw::{DrawList, UiTexture};
use crate::style::{self, *};
use crate::text::{self, LabelStyle, UiLabel};
use crate::*;

/// `UiCheck::style` values: Godot's CheckBox (a box, a radio in a group) and CheckButton (a
/// switch).
pub const CHECK_BOX: u8 = 0;
pub const CHECK_SWITCH: u8 = 1;

/// `UiLink::underline` values (Godot's underline modes).
pub const UNDERLINE_ALWAYS: u8 = 0;
pub const UNDERLINE_ON_HOVER: u8 = 1;
pub const UNDERLINE_NEVER: u8 = 2;

/// Blob of a link button: the URI it opens when pressed.
pub const URI_BLOB: &str = "luna-ui::uri";

component! {
    /// A themed button with text and an icon (Godot's Button). Its text is the `text` blob laid
    /// out by its `UiLabel` (`h_align` is Godot's `alignment`; autowrap, overrun, clipping,
    /// trim flags and direction as a label's). `icon` is a texture entity (none: the theme's
    /// `icon`, if any); `icon_align` and `v_icon_align` take the label's `ALIGN_*` and
    /// `VALIGN_*` values; `expand_icon` fits the icon to the room the text leaves.
    pub struct UiButton {
        pub icon: Option<Entity>,
        pub flat: bool,
        pub icon_align: u8,
        pub v_icon_align: u8,
        pub expand_icon: bool,
    }
}

impl Default for UiButton {
    fn default() -> Self {
        UiButton {
            icon: None,
            flat: false,
            icon_align: text::ALIGN_LEFT,
            v_icon_align: text::VALIGN_CENTER,
            expand_icon: false,
        }
    }
}

component! {
    /// A check indicator beside a button's text (`CHECK_*`): a box before it (a radio button
    /// while the button is in a group) or a switch after it.
    #[derive(Default)]
    pub struct UiCheck { pub style: u8 }
}

component! {
    /// A link (Godot's LinkButton): its text underlined by `underline` (`UNDERLINE_*`); pressing
    /// it opens the `URI_BLOB` URI.
    #[derive(Default)]
    pub struct UiLink { pub underline: u8 }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiButton>();
    registry.register::<UiCheck>();
    registry.register::<UiLink>();
    registry.register_blob(URI_BLOB);
}

/// Sets the URI link button `e` opens.
pub fn set_link_uri(registry: &mut Registry, e: Entity, uri: &str) {
    let id = registry.register_blob(URI_BLOB);
    registry.set_blob(e, id, uri.as_bytes().to_vec());
}

/// Opens link button `e`'s URI through the platform, if it has one.
pub(crate) fn open_link(registry: &Registry, e: Entity) {
    if registry.get::<UiLink>(e).is_none() {
        return;
    }
    let uri = registry
        .blob_id(URI_BLOB)
        .and_then(|id| registry.blob(e, id));
    let uri = String::from_utf8_lossy(uri.unwrap_or_default());
    if uri.is_empty() {
        return;
    }
    if let Some(s) = luna_platform_module::services(registry)
        && let Err(err) = s.open_uri(&uri)
    {
        log::warn!("link button {}: {err}", e.to_bits());
    }
}

/// Whether `e` is a text button: its label's text is placed and coloured by the button.
pub(crate) fn is_text_button(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiButton>(e).is_some() || registry.get::<UiLink>(e).is_some()
}

macro_rules! button_items {
    ($($extra:expr),* $(,)?) => {
        &[
            (DATA_FONT, "font"),
            (DATA_FONT_SIZE, "font_size"),
            (DATA_CONSTANT, "line_spacing"),
            (DATA_CONSTANT, "outline_size"),
            (DATA_COLOR, "font_outline_color"),
            (DATA_COLOR, "font_color"),
            (DATA_COLOR, "font_focus_color"),
            (DATA_COLOR, "font_pressed_color"),
            (DATA_COLOR, "font_hover_color"),
            (DATA_COLOR, "font_hover_pressed_color"),
            (DATA_COLOR, "font_disabled_color"),
            (DATA_COLOR, "icon_normal_color"),
            (DATA_COLOR, "icon_focus_color"),
            (DATA_COLOR, "icon_pressed_color"),
            (DATA_COLOR, "icon_hover_color"),
            (DATA_COLOR, "icon_hover_pressed_color"),
            (DATA_COLOR, "icon_disabled_color"),
            (DATA_CONSTANT, "h_separation"),
            (DATA_CONSTANT, "icon_max_width"),
            (DATA_CONSTANT, "align_to_largest_stylebox"),
            (DATA_ICON, "icon"),
            (DATA_STYLEBOX, "normal"),
            (DATA_STYLEBOX, "hover"),
            (DATA_STYLEBOX, "pressed"),
            (DATA_STYLEBOX, "disabled"),
            (DATA_STYLEBOX, "hover_pressed"),
            (DATA_STYLEBOX, "focus"),
            (DATA_STYLEBOX, "normal_mirrored"),
            (DATA_STYLEBOX, "hover_mirrored"),
            (DATA_STYLEBOX, "pressed_mirrored"),
            (DATA_STYLEBOX, "disabled_mirrored"),
            (DATA_STYLEBOX, "hover_pressed_mirrored"),
            $($extra),*
        ]
    };
}

const BUTTON_ITEMS: &[(u8, &str)] = button_items!();
const CHECK_BOX_ITEMS: &[(u8, &str)] = button_items!(
    (DATA_CONSTANT, "check_v_offset"),
    (DATA_COLOR, "checkbox_checked_color"),
    (DATA_COLOR, "checkbox_unchecked_color"),
    (DATA_ICON, "checked"),
    (DATA_ICON, "unchecked"),
    (DATA_ICON, "radio_checked"),
    (DATA_ICON, "radio_unchecked"),
    (DATA_ICON, "checked_disabled"),
    (DATA_ICON, "unchecked_disabled"),
    (DATA_ICON, "radio_checked_disabled"),
    (DATA_ICON, "radio_unchecked_disabled"),
);
const CHECK_SWITCH_ITEMS: &[(u8, &str)] = button_items!(
    (DATA_CONSTANT, "check_v_offset"),
    (DATA_COLOR, "button_checked_color"),
    (DATA_COLOR, "button_unchecked_color"),
    (DATA_ICON, "checked"),
    (DATA_ICON, "unchecked"),
    (DATA_ICON, "checked_disabled"),
    (DATA_ICON, "unchecked_disabled"),
    (DATA_ICON, "checked_mirrored"),
    (DATA_ICON, "unchecked_mirrored"),
    (DATA_ICON, "checked_disabled_mirrored"),
    (DATA_ICON, "unchecked_disabled_mirrored"),
);
const OPTION_ITEMS: &[(u8, &str)] = button_items!(
    (DATA_ICON, "arrow"),
    (DATA_CONSTANT, "arrow_margin"),
    (DATA_CONSTANT, "modulate_arrow"),
);
const LINK_ITEMS: &[(u8, &str)] = &[
    (DATA_FONT, "font"),
    (DATA_FONT_SIZE, "font_size"),
    (DATA_CONSTANT, "outline_size"),
    (DATA_CONSTANT, "underline_spacing"),
    (DATA_COLOR, "font_outline_color"),
    (DATA_COLOR, "font_color"),
    (DATA_COLOR, "font_focus_color"),
    (DATA_COLOR, "font_pressed_color"),
    (DATA_COLOR, "font_hover_color"),
    (DATA_COLOR, "font_hover_pressed_color"),
    (DATA_COLOR, "font_disabled_color"),
    (DATA_STYLEBOX, "focus"),
];

/// The theme items a text button reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    if registry.get::<UiLink>(e).is_some() {
        return Some(LINK_ITEMS);
    }
    registry.get::<UiButton>(e)?;
    if registry
        .get::<super::menu_button::UiOptionButton>(e)
        .is_some()
    {
        return Some(OPTION_ITEMS);
    }
    Some(match registry.get::<UiCheck>(e).map(|c| c.style) {
        Some(CHECK_BOX) => CHECK_BOX_ITEMS,
        Some(_) => CHECK_SWITCH_ITEMS,
        None => BUTTON_ITEMS,
    })
}

fn has(registry: &Registry, e: Entity, dt: u8, name: &str) -> bool {
    style::has(registry, e, dt, name, "")
}

fn rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn focus_shown(registry: &Registry, e: Entity) -> bool {
    let all = STATE_FOCUSED | STATE_FOCUS_VISIBLE;
    registry
        .get::<UiState>(e)
        .is_some_and(|s| s.flags & all == all)
}

fn texture_size(registry: &Registry, t: Option<Entity>) -> Option<[f32; 2]> {
    let t = registry.get::<UiTexture>(t?)?;
    Some([t.width as f32, t.height as f32])
}

/// Box `name`, or its `_mirrored` variant under a right-to-left layout when the theme has one.
fn named_box(registry: &Registry, e: Entity, name: &str, rtl: bool) -> Option<Entity> {
    let mirrored = format!("{name}_mirrored");
    let name = if rtl && has(registry, e, DATA_STYLEBOX, &mirrored) {
        &mirrored
    } else {
        name
    };
    value(registry, e, DATA_STYLEBOX, name).entity()
}

/// The style box of `e`'s draw mode (Godot's `_get_current_stylebox`).
fn current_box(registry: &Registry, e: Entity) -> Option<Entity> {
    let rtl = rtl(registry, e);
    let name = match draw_mode(registry, e) {
        DRAW_HOVER_PRESSED if has(registry, e, DATA_STYLEBOX, "hover_pressed") => "hover_pressed",
        DRAW_HOVER_PRESSED | DRAW_PRESSED => "pressed",
        DRAW_HOVER => "hover",
        DRAW_DISABLED => "disabled",
        _ => "normal",
    };
    named_box(registry, e, name, rtl)
}

/// The largest margins per side (left, top, right, bottom) of `e`'s state boxes, and the
/// largest of their minimum sizes and those margins (Godot's `max_style_size`).
fn largest(registry: &Registry, e: Entity) -> ([f32; 4], [f32; 2]) {
    let rtl = rtl(registry, e);
    let mut names = vec!["normal"];
    if has(registry, e, DATA_STYLEBOX, "hover_pressed") {
        names.push("hover_pressed");
    }
    names.extend(["pressed", "hover", "disabled"]);
    let (mut m, mut size) = ([0.0f32; 4], [0.0f32; 2]);
    for n in names {
        let Some(b) = named_box(registry, e, n, rtl).and_then(|b| StyleBox::get(registry, b))
        else {
            continue;
        };
        let min = b.min_size();
        size = [size[0].max(min[0]), size[1].max(min[1])];
        for (side, v) in m.iter_mut().enumerate() {
            *v = v.max(b.margin(side));
        }
    }
    let size = [size[0].max(m[0] + m[2]), size[1].max(m[1] + m[3])];
    (m, size)
}

/// The margins `e`'s content sits in and the padding its minimum adds: the current box's, or
/// the largest ones with the theme's `align_to_largest_stylebox`.
fn margins(registry: &Registry, e: Entity) -> ([f32; 4], [f32; 2]) {
    if value(registry, e, DATA_CONSTANT, "align_to_largest_stylebox").int() != 0 {
        return largest(registry, e);
    }
    let Some(b) = current_box(registry, e).and_then(|b| StyleBox::get(registry, b)) else {
        return ([0.0; 4], [0.0; 2]);
    };
    ([0, 1, 2, 3].map(|s| b.margin(s)), b.min_size())
}

fn separation(registry: &Registry, e: Entity) -> f32 {
    value(registry, e, DATA_CONSTANT, "h_separation")
        .int()
        .max(0) as f32
}

/// `size` scaled down to the theme's `icon_max_width`, keeping its aspect.
fn fit_icon(registry: &Registry, e: Entity, size: [f32; 2]) -> [f32; 2] {
    let max = value(registry, e, DATA_CONSTANT, "icon_max_width").int() as f32;
    if max > 0.0 && size[0] > max {
        [max, size[1] * max / size[0]]
    } else {
        size
    }
}

fn icon_of(registry: &Registry, e: Entity) -> Option<Entity> {
    let own = registry.get::<UiButton>(e).and_then(|b| b.icon);
    own.or_else(|| {
        has(registry, e, DATA_ICON, "icon")
            .then(|| value(registry, e, DATA_ICON, "icon").entity())
            .flatten()
    })
}

/// The check indicator of `e`: the textures for on and off in its state, and the room it
/// takes (fitted).
struct Indicator {
    on: Option<Entity>,
    off: Option<Entity>,
    size: [f32; 2],
    switch: bool,
}

fn indicator(registry: &Registry, e: Entity) -> Option<Indicator> {
    let c = registry.get::<UiCheck>(e)?;
    let p = registry.get::<UiPressable>(e).copied().unwrap_or_default();
    let icon = |n: &str| value(registry, e, DATA_ICON, n).entity();
    let grow = |a: [f32; 2], t: Option<Entity>| {
        let s = texture_size(registry, t).unwrap_or_default();
        [a[0].max(s[0]), a[1].max(s[1])]
    };
    let dis = if p.disabled { "_disabled" } else { "" };
    let (on, off, size) = if c.style == CHECK_BOX {
        let radio = if p.group.is_some() { "radio_" } else { "" };
        let all = [
            "checked",
            "unchecked",
            "radio_checked",
            "radio_unchecked",
            "checked_disabled",
            "unchecked_disabled",
            "radio_checked_disabled",
            "radio_unchecked_disabled",
        ];
        let size = all.iter().fold([0.0; 2], |a, n| grow(a, icon(n)));
        let on = icon(&format!("{radio}checked{dis}"));
        let off = icon(&format!("{radio}unchecked{dis}"));
        (on, off, size)
    } else {
        let mir = if rtl(registry, e) { "_mirrored" } else { "" };
        let on = icon(&format!("checked{dis}{mir}"));
        let off = icon(&format!("unchecked{dis}{mir}"));
        (on, off, grow(grow([0.0; 2], on), off))
    };
    Some(Indicator {
        on,
        off,
        size: fit_icon(registry, e, size),
        switch: c.style != CHECK_BOX,
    })
}

/// The room a check indicator takes before (`.0`) and after (`.1`) the text.
fn internal(registry: &Registry, e: Entity) -> [f32; 2] {
    if let Some((_, [w, _])) = super::menu_button::option_arrow(registry, e) {
        return if rtl(registry, e) { [w, 0.0] } else { [0.0, w] };
    }
    let Some(ind) = indicator(registry, e) else {
        return [0.0; 2];
    };
    let w = ind.size[0];
    if ind.switch != rtl(registry, e) {
        [0.0, w]
    } else {
        [w, 0.0]
    }
}

/// Where a button's parts go at `size`.
struct Layout {
    /// The icon and its rect.
    icon: Option<(Entity, [f32; 4])>,
    /// The text's top-left corner and its box width; none without text.
    text: Option<([f32; 2], f32)>,
    /// The text's size as laid out (0 without text).
    text_size: [f32; 2],
    font_h: f32,
    /// The text's lines at its box width.
    lines: Option<Lines>,
    /// Where the text box goes at any size, without an icon.
    text_box: Option<TextBox>,
}

/// Where the text of a text button without an icon goes: its margins, the room its check
/// indicator takes on each side, its alignment and its text's size, so the box is placed at
/// another size without laying the button out again.
pub(crate) struct TextBox {
    m: [f32; 4],
    left: f32,
    right: f32,
    center: bool,
    ts: [f32; 2],
}

impl TextBox {
    /// The text's top-left corner and the box it is laid out in, at `size` (as [`layout`]).
    pub(crate) fn place(&self, size: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let m = self.m;
        let rem = [
            size[0] - m[0] - m[2] - self.left - self.right,
            size[1] - m[1] - m[3],
        ];
        let width = rem[0].max(1.0).ceil();
        let mut x = m[0] + self.left;
        if self.center {
            x += (rem[0] - width) / 2.0;
        }
        let y = (rem[1] - self.ts[1]) / 2.0 + m[1];
        ([x, y], [width, self.ts[1]])
    }
}

fn lines(registry: &Registry, e: Entity, width: f32) -> Option<Lines> {
    Lines::with_inset(registry, e, width, Inset::default())
}

/// The text's size at `width`: the widest line by the height of the lines (0 when empty).
fn text_size(l: &Lines) -> [f32; 2] {
    if l.s.chars == 0 { [0.0; 2] } else { l.min }
}

/// Godot's Button layout at `size` (its draw and the text width its minimum reads).
fn layout(registry: &Registry, e: Entity, size: [f32; 2]) -> Layout {
    let b = registry.get::<UiButton>(e).copied().unwrap_or_default();
    let label = registry.get::<UiLabel>(e).copied().unwrap_or_default();
    let (m, _) = margins(registry, e);
    let sep = separation(registry, e);
    let [il, ir] = internal(registry, e);
    let left = if il > 0.0 { il + sep } else { 0.0 };
    let right = if ir > 0.0 { ir + sep } else { 0.0 };
    let custom = [size[0] - m[0] - m[2] - left - right, size[1] - m[1] - m[3]];
    let mut rem = custom;
    let first = lines(registry, e, custom[0].max(1.0).ceil());
    let has_text = first.as_ref().is_some_and(|l| l.s.chars > 0);
    let ts = first.as_ref().map_or([0.0; 2], text_size);
    let clipped = label.clip_text
        || label.overrun != text::OVERRUN_NO_TRIMMING
        || label.autowrap != text::AUTOWRAP_OFF;
    let swap = |a: u8| match (rtl(registry, e), a) {
        (true, text::ALIGN_LEFT) => text::ALIGN_RIGHT,
        (true, text::ALIGN_RIGHT) => text::ALIGN_LEFT,
        _ => a,
    };
    let (ialign, align) = (swap(b.icon_align), swap(label.h_align));
    let mut icon = None;
    let icon_entity = icon_of(registry, e);
    if let Some(t) = icon_entity
        && let Some(natural) = texture_size(registry, Some(t))
    {
        let mut isz = natural;
        if b.expand_icon {
            let mut room = custom;
            if !clipped && ialign != text::ALIGN_H_CENTER && ts[0] > 0.0 {
                room[0] -= ts[0] + sep;
            }
            if b.v_icon_align != text::VALIGN_CENTER {
                room[1] -= ts[1];
            }
            let (mut w, mut h) = (natural[0] * room[1] / natural[1], room[1]);
            if w > room[0] {
                w = room[0];
                h = natural[1] * w / natural[0];
            }
            isz = [w, h];
        }
        let isz = fit_icon(registry, e, isz).map(f32::round);
        if isz[0] > 0.0 {
            let x = match ialign {
                text::ALIGN_H_CENTER => (custom[0] - isz[0]) / 2.0 + m[0] + left,
                text::ALIGN_RIGHT => size[0] - m[2] - right - isz[0],
                _ => m[0] + left,
            };
            let y = match b.v_icon_align {
                text::VALIGN_CENTER => (custom[1] - isz[1]) / 2.0 + m[1],
                text::VALIGN_BOTTOM => size[1] - m[3] - isz[1],
                _ => m[1],
            };
            icon = Some((t, [x.floor(), y.floor(), isz[0], isz[1]]));
        }
        if has_text {
            if ialign != text::ALIGN_H_CENTER {
                rem[0] -= isz[0] + sep;
            }
            if b.v_icon_align != text::VALIGN_CENTER {
                rem[1] -= isz[1];
            }
        }
    }
    let width = rem[0].max(1.0).ceil();
    let shaped = if width == custom[0].max(1.0).ceil() {
        first
    } else {
        lines(registry, e, width)
    };
    let font_h = shaped.as_ref().map_or(0.0, |l| l.font_h);
    let ts = shaped.as_ref().map_or([0.0; 2], text_size);
    let text = has_text.then(|| {
        let mut x = m[0] + left;
        if align == text::ALIGN_H_CENTER {
            x += (rem[0] - width) / 2.0;
        }
        if ialign == text::ALIGN_LEFT && icon.is_some() {
            x += custom[0] - rem[0];
        }
        let mut y = (rem[1] - ts[1]) / 2.0 + m[1];
        if b.v_icon_align == text::VALIGN_TOP && icon.is_some() {
            y += custom[1] - rem[1];
        }
        ([x, y], width)
    });
    let text_box = (icon_entity.is_none() && has_text).then_some(TextBox {
        m,
        left,
        right,
        center: align == text::ALIGN_H_CENTER,
        ts,
    });
    Layout {
        icon,
        text,
        text_size: ts,
        font_h,
        lines: shaped,
        text_box,
    }
}

/// A text button's content minimum at `width` (Godot's `get_minimum_size` of Button,
/// CheckBox, CheckButton and LinkButton).
pub(crate) fn measure(registry: &Registry, e: Entity, width: f32) -> [f32; 2] {
    if registry.get::<UiLink>(e).is_some() {
        let Some(l) = lines(registry, e, width.max(1.0)) else {
            return [0.0; 2];
        };
        let mut min = text_size(&l);
        if l.s.label.overrun != text::OVERRUN_NO_TRIMMING {
            min[0] = 0.0;
        }
        return min;
    }
    let height = registry.get::<UiRect>(e).map_or(0.0, |r| r.size[1]);
    let lay = layout(registry, e, [width, height]);
    let b = registry.get::<UiButton>(e).copied().unwrap_or_default();
    let label = registry.get::<UiLabel>(e).copied().unwrap_or_default();
    let mut min = lay.text_size;
    if label.clip_text
        || label.overrun != text::OVERRUN_NO_TRIMMING
        || label.autowrap != text::AUTOWRAP_OFF
    {
        min[0] = 0.0;
    }
    let has_text = lay.text.is_some();
    let sep = separation(registry, e);
    if !b.expand_icon
        && let Some(natural) = icon_of(registry, e).and_then(|t| texture_size(registry, Some(t)))
    {
        let isz = fit_icon(registry, e, natural);
        if b.v_icon_align == text::VALIGN_CENTER {
            min[1] = min[1].max(isz[1]);
        } else {
            min[1] += isz[1];
        }
        if b.icon_align != text::ALIGN_H_CENTER {
            min[0] += isz[0] + if has_text { sep } else { 0.0 };
        } else {
            min[0] = min[0].max(isz[0]);
        }
    }
    if has_text {
        if b.v_icon_align == text::VALIGN_CENTER {
            min[1] = min[1].max(lay.font_h);
        } else {
            min[1] += lay.font_h;
        }
    }
    let (_, pad) = margins(registry, e);
    let mut min = [min[0] + pad[0], min[1] + pad[1]];
    if let Some(ind) = indicator(registry, e).filter(|i| i.size[0] > 0.0 || i.size[1] > 0.0) {
        let (_, pad) = largest(registry, e);
        let mut c = [min[0] - pad[0], min[1] - pad[1]];
        if c[0] > 0.0 && ind.size[0] > 0.0 {
            c[0] += sep;
        }
        c[0] += ind.size[0];
        c[1] = c[1].max(ind.size[1]);
        min = [c[0] + pad[0], c[1] + pad[1]];
    }
    option_min(registry, e, min)
}

/// An option button's minimum (Godot's OptionButton `get_minimum_size`): with
/// `fit_to_longest_item` at least its widest item's, then room for the arrow, then at least as
/// wide as its menu.
fn option_min(registry: &Registry, e: Entity, mut min: [f32; 2]) -> [f32; 2] {
    let Some(&o) = registry.get::<super::menu_button::UiOptionButton>(e) else {
        return min;
    };
    let (_, pad) = largest(registry, e);
    if o.fit_to_longest_item {
        min = [
            min[0].max(o.longest[0] + pad[0]),
            min[1].max(o.longest[1] + pad[1]),
        ];
    }
    if let Some((_, a)) = super::menu_button::option_arrow(registry, e) {
        let sep = value(registry, e, DATA_CONSTANT, "h_separation")
            .int()
            .max(0) as f32;
        let c = [min[0] - pad[0] + a[0] + sep, (min[1] - pad[1]).max(a[1])];
        min = [c[0] + pad[0], c[1] + pad[1]];
    }
    if o.fit_to_longest_item {
        min[0] = min[0].max(o.popup_width);
    }
    min
}

/// The colour of a text button's text in its draw mode.
pub(crate) fn text_color(registry: &Registry, e: Entity) -> Option<[f32; 4]> {
    let link = registry.get::<UiLink>(e).is_some();
    if !link && registry.get::<UiButton>(e).is_none() {
        return None;
    }
    let c = |n: &str| value(registry, e, DATA_COLOR, n).color();
    let pressed = || match has(registry, e, DATA_COLOR, "font_pressed_color") {
        true => c("font_pressed_color"),
        false => c("font_color"),
    };
    Some(match draw_mode(registry, e) {
        DRAW_NORMAL if focus_shown(registry, e) => c("font_focus_color"),
        DRAW_NORMAL => c("font_color"),
        DRAW_HOVER_PRESSED if !link => c("font_hover_pressed_color"),
        DRAW_HOVER_PRESSED | DRAW_PRESSED => pressed(),
        DRAW_HOVER => c("font_hover_color"),
        _ => c("font_disabled_color"),
    })
}

/// The icon modulate of button `e` in its draw mode; colours the theme lacks are white.
fn icon_color(registry: &Registry, e: Entity) -> [f32; 4] {
    let name = match draw_mode(registry, e) {
        DRAW_NORMAL if focus_shown(registry, e) => "icon_focus_color",
        DRAW_NORMAL => "icon_normal_color",
        DRAW_HOVER_PRESSED => "icon_hover_pressed_color",
        DRAW_PRESSED => "icon_pressed_color",
        DRAW_HOVER => "icon_hover_color",
        _ => "icon_disabled_color",
    };
    if has(registry, e, DATA_COLOR, name) {
        value(registry, e, DATA_COLOR, name).color()
    } else if name == "icon_disabled_color" {
        [1.0, 1.0, 1.0, 0.4]
    } else {
        [1.0; 4]
    }
}

/// A text button's text style and glyphs, with its text box and lines when they can be placed
/// again at another size.
type ButtonText = (LabelStyle, Vec<GlyphDraw>, Option<(TextBox, Kept)>);

/// The glyphs of text button `e` at `size`, placed where the button puts its text, and how to
/// place them at another size without laying the button out again, when that can be done.
pub(crate) fn text_draws(registry: &Registry, e: Entity, size: [f32; 2]) -> Option<ButtonText> {
    let (at, area, l, text_box) = if registry.get::<UiLink>(e).is_some() {
        let l = lines(registry, e, size[0].max(1.0))?;
        let area = [size[0].max(1.0), text_size(&l)[1]];
        ([0.0; 2], area, l, None)
    } else {
        let lay = layout(registry, e, size);
        let (at, width) = lay.text?;
        // The layout's lines are broken at the text's box width.
        (at, [width, lay.text_size[1]], lay.lines?, lay.text_box)
    };
    let (style, mut glyphs, kept) = draws_kept(registry, e, area, l)?;
    shift(&mut glyphs, at);
    Some((style, glyphs, text_box.zip(kept)))
}

/// Moves `glyphs` by `at`.
pub(crate) fn shift(glyphs: &mut [GlyphDraw], at: [f32; 2]) {
    for g in glyphs {
        g.at = [g.at[0] + at[0], g.at[1] + at[1]];
    }
}

/// What text button `e` draws behind its text: its state's style box (unless flat), the focus
/// box while its focus shows, its icon, its check indicator, a link's underline.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    if !is_text_button(registry, e) || registry.get::<UiNode>(e).is_none() {
        return vec![];
    }
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let full = [0.0, 0.0, size[0], size[1]];
    let mut l = DrawList::new();
    let focus = focus_shown(registry, e)
        .then(|| value(registry, e, DATA_STYLEBOX, "focus").entity())
        .flatten();
    if registry.get::<UiLink>(e).is_some() {
        if let Some(f) = focus {
            l.style_box(f, full);
        }
        underline(registry, e, size, &mut l);
        return l.to_bytes();
    }
    let flat = registry.get::<UiButton>(e).is_some_and(|b| b.flat);
    if !flat && let Some(b) = current_box(registry, e) {
        l.style_box(b, full);
    }
    if let Some(f) = focus {
        l.style_box(f, full);
    }
    // Laying out the text only to place the icon is wasted without one.
    let icon = icon_of(registry, e).and_then(|_| layout(registry, e, size).icon);
    if let Some((t, rect)) = icon {
        l.texture_rect(t, rect, false, icon_color(registry, e), false);
    }
    if let Some(ind) = indicator(registry, e) {
        check(registry, e, size, &ind, &mut l);
    }
    if let Some((t, a)) = super::menu_button::option_arrow(registry, e) {
        let margin = value(registry, e, DATA_CONSTANT, "arrow_margin").int() as f32;
        let x = if rtl(registry, e) {
            margin
        } else {
            size[0] - margin - a[0]
        };
        let y = ((size[1] - a[1]) / 2.0).abs().trunc();
        let modulate = value(registry, e, DATA_CONSTANT, "modulate_arrow").int() != 0;
        let colour = match modulate {
            true => text_color(registry, e).unwrap_or([1.0; 4]),
            false => [1.0; 4],
        };
        l.texture(t, [x, y], colour);
    }
    l.to_bytes()
}

/// A check indicator: on or off by whether the button reads pressed, beside the `normal` box's
/// margin.
fn check(registry: &Registry, e: Entity, size: [f32; 2], ind: &Indicator, l: &mut DrawList) {
    let normal = value(registry, e, DATA_STYLEBOX, "normal").entity();
    let normal = normal.and_then(|b| StyleBox::get(registry, b));
    let margin = |side| normal.as_ref().map_or(0.0, |b| b.margin(side));
    let at_end = ind.switch != rtl(registry, e);
    let x = if at_end {
        size[0] - margin(style::SIDE_RIGHT) - ind.size[0]
    } else {
        margin(style::SIDE_LEFT)
    };
    let offset = value(registry, e, DATA_CONSTANT, "check_v_offset").int() as f32;
    let mid = (size[1] - ind.size[1]) / 2.0;
    // A box's position is truncated, a switch's is not.
    let y = if ind.switch { mid } else { mid.trunc() } + offset;
    let on = button::is_pressed(registry, e);
    let (t, color) = match (on, ind.switch) {
        (true, false) => (ind.on, "checkbox_checked_color"),
        (false, false) => (ind.off, "checkbox_unchecked_color"),
        (true, true) => (ind.on, "button_checked_color"),
        (false, true) => (ind.off, "button_unchecked_color"),
    };
    if let Some(t) = t
        && let Some(ts) = texture_size(registry, Some(t))
    {
        let [w, h] = fit_icon(registry, e, ts);
        let color = value(registry, e, DATA_COLOR, color).color();
        l.texture_rect(t, [x, y, w, h], false, color, false);
    }
}

/// A link's underline in its text colour, when its mode and state ask for one.
fn underline(registry: &Registry, e: Entity, size: [f32; 2], l: &mut DrawList) {
    let mode = registry
        .get::<UiLink>(e)
        .map_or(UNDERLINE_NEVER, |u| u.underline);
    let shown = match draw_mode(registry, e) {
        DRAW_NORMAL | DRAW_DISABLED => mode == UNDERLINE_ALWAYS,
        _ => mode != UNDERLINE_NEVER,
    };
    let Some(lines) = lines(registry, e, size[0].max(1.0)).filter(|_| shown) else {
        return;
    };
    let Some(line) = lines.paras.first().and_then(|p| p.lines.first()) else {
        return;
    };
    let Some(t) = crate::text::read(registry) else {
        return;
    };
    let st = &lines.s.style;
    let metrics = t.db().metrics(st.font, st.size);
    let spacing = value(registry, e, DATA_CONSTANT, "underline_spacing").int();
    let y = (line.ascent as i32 + spacing + metrics.underline_position as i32) as f32;
    let thickness = (metrics.underline_thickness as i32).max(1) as f32;
    let width = line.text.width.trunc();
    let x = if rtl(registry, e) {
        size[0] - width
    } else {
        0.0
    };
    let color = text_color(registry, e).unwrap_or([1.0; 4]);
    l.line([x, y], [x + width, y], color, thickness, false);
}
