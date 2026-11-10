//! Style boxes: resource entities holding one of `UiStyleBoxEmpty`, `UiStyleBoxFlat`,
//! `UiStyleBoxTexture` or `UiStyleBoxLine`. Nodes draw them with `DrawList::style_box`; one box
//! shared by many nodes restyles them all when it changes.
//!
//! Margins and sides are ordered left, top, right, bottom; corners top-left, top-right,
//! bottom-right, bottom-left. A content margin below 0 is unset: the box's own margin (border
//! width, texture margin, half the line thickness, 0) applies instead.

use luna_ecs::{Entity, Registry, component};
use luna_renderer::{PrimKind, pack_color, prim_flags as pf};

use crate::draw::paint::Painter;

pub const SIDE_LEFT: usize = 0;
pub const SIDE_TOP: usize = 1;
pub const SIDE_RIGHT: usize = 2;
pub const SIDE_BOTTOM: usize = 3;

/// `UiStyleBoxTexture::axis_stretch` values (Godot's `AxisStretchMode`).
pub const AXIS_STRETCH: u8 = 0;
pub const AXIS_TILE: u8 = 1;
pub const AXIS_TILE_FIT: u8 = 2;

component! {
    /// A style box that draws nothing.
    pub struct UiStyleBoxEmpty { pub content_margins: [f32; 4] }
}

component! {
    /// A rounded rectangle with per-side borders, per-corner radii, skew and a drop shadow.
    /// `corner_detail` (1..20) is the number of segments per corner arc; `aa_size` (0.01..10)
    /// the width of the anti-aliased edge in physical pixels. Sharp unskewed boxes are never
    /// anti-aliased.
    pub struct UiStyleBoxFlat {
        #[color(srgb)] pub bg_color: [f32; 4],
        #[color(srgb)] pub border_color: [f32; 4],
        #[color(srgb)] pub shadow_color: [f32; 4],
        pub content_margins: [f32; 4],
        pub expand_margins: [f32; 4],
        pub border_widths: [i32; 4],
        pub corner_radii: [i32; 4],
        pub skew: [f32; 2],
        pub shadow_offset: [f32; 2],
        pub aa_size: f32,
        pub corner_detail: i32,
        pub shadow_size: i32,
        pub draw_center: bool,
        pub border_blend: bool,
        pub anti_aliasing: bool,
    }
}

component! {
    /// A nine-patch of texture entity `texture`: `region` in texels (all zero = the whole
    /// texture), `texture_margins` drawn unscaled, the centre bands stretched or tiled per axis
    /// (`AXIS_*`, horizontal then vertical).
    pub struct UiStyleBoxTexture {
        pub texture: Option<Entity>,
        #[color(srgb)] pub modulate: [f32; 4],
        pub content_margins: [f32; 4],
        pub texture_margins: [f32; 4],
        pub expand_margins: [f32; 4],
        pub region: [f32; 4],
        pub axis_stretch: [u8; 2],
        pub draw_center: bool,
    }
}

component! {
    /// A solid bar `thickness` thick along the top (or, `vertical`, the left) edge of the
    /// rect, extended by `grow_begin` and `grow_end` past its ends.
    pub struct UiStyleBoxLine {
        #[color(srgb)] pub color: [f32; 4],
        pub content_margins: [f32; 4],
        pub grow_begin: f32,
        pub grow_end: f32,
        pub thickness: i32,
        pub vertical: bool,
    }
}

impl Default for UiStyleBoxEmpty {
    fn default() -> Self {
        UiStyleBoxEmpty {
            content_margins: [-1.0; 4],
        }
    }
}

impl Default for UiStyleBoxFlat {
    fn default() -> Self {
        UiStyleBoxFlat {
            bg_color: [0.6, 0.6, 0.6, 1.0],
            border_color: [0.8, 0.8, 0.8, 1.0],
            shadow_color: [0.0, 0.0, 0.0, 0.6],
            content_margins: [-1.0; 4],
            expand_margins: [0.0; 4],
            border_widths: [0; 4],
            corner_radii: [0; 4],
            skew: [0.0; 2],
            shadow_offset: [0.0; 2],
            aa_size: 1.0,
            corner_detail: 8,
            shadow_size: 0,
            draw_center: true,
            border_blend: false,
            anti_aliasing: true,
        }
    }
}

impl Default for UiStyleBoxTexture {
    fn default() -> Self {
        UiStyleBoxTexture {
            texture: None,
            modulate: [1.0; 4],
            content_margins: [-1.0; 4],
            texture_margins: [0.0; 4],
            expand_margins: [0.0; 4],
            region: [0.0; 4],
            axis_stretch: [AXIS_STRETCH; 2],
            draw_center: true,
        }
    }
}

impl Default for UiStyleBoxLine {
    fn default() -> Self {
        UiStyleBoxLine {
            color: [0.0, 0.0, 0.0, 1.0],
            content_margins: [-1.0; 4],
            grow_begin: 1.0,
            grow_end: 1.0,
            thickness: 1,
            vertical: false,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiStyleBoxEmpty>();
    registry.register::<UiStyleBoxFlat>();
    registry.register::<UiStyleBoxTexture>();
    registry.register::<UiStyleBoxLine>();
}

/// The style box an entity holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StyleBox {
    Empty(UiStyleBoxEmpty),
    Flat(UiStyleBoxFlat),
    Texture(UiStyleBoxTexture),
    Line(UiStyleBoxLine),
}

/// `rect` (x, y, width, height) with each side moved out by `by` (left, top, right, bottom).
pub(crate) fn grow_sides(rect: [f32; 4], by: [f32; 4]) -> [f32; 4] {
    [
        rect[0] - by[0],
        rect[1] - by[1],
        rect[2] + by[0] + by[2],
        rect[3] + by[1] + by[3],
    ]
}

impl StyleBox {
    /// The style box `e` holds, if any.
    pub fn get(registry: &Registry, e: Entity) -> Option<StyleBox> {
        if let Some(b) = registry.get::<UiStyleBoxFlat>(e) {
            Some(StyleBox::Flat(*b))
        } else if let Some(b) = registry.get::<UiStyleBoxTexture>(e) {
            Some(StyleBox::Texture(*b))
        } else if let Some(b) = registry.get::<UiStyleBoxLine>(e) {
            Some(StyleBox::Line(*b))
        } else {
            registry
                .get::<UiStyleBoxEmpty>(e)
                .map(|b| StyleBox::Empty(*b))
        }
    }

    pub fn content_margins(&self) -> [f32; 4] {
        match self {
            StyleBox::Empty(b) => b.content_margins,
            StyleBox::Flat(b) => b.content_margins,
            StyleBox::Texture(b) => b.content_margins,
            StyleBox::Line(b) => b.content_margins,
        }
    }

    /// The box's own margins, used where no content margin is set.
    fn style_margins(&self) -> [f32; 4] {
        match self {
            StyleBox::Empty(_) => [0.0; 4],
            StyleBox::Flat(b) => b.border_widths.map(|w| w as f32),
            StyleBox::Texture(b) => b.texture_margins,
            StyleBox::Line(b) => {
                let half = b.thickness as f32 / 2.0;
                if b.vertical {
                    [half, 0.0, half, 0.0]
                } else {
                    [0.0, half, 0.0, half]
                }
            }
        }
    }

    /// The margin between the box's edge and its content on `side` (`SIDE_*`).
    pub fn margin(&self, side: usize) -> f32 {
        let content = self.content_margins()[side];
        if content < 0.0 {
            self.style_margins()[side]
        } else {
            content
        }
    }

    /// Left plus right and top plus bottom margins.
    pub fn min_size(&self) -> [f32; 2] {
        [
            self.margin(SIDE_LEFT) + self.margin(SIDE_RIGHT),
            self.margin(SIDE_TOP) + self.margin(SIDE_BOTTOM),
        ]
    }

    /// Where the content starts inside the box: the left and top margins.
    pub fn offset(&self) -> [f32; 2] {
        [self.margin(SIDE_LEFT), self.margin(SIDE_TOP)]
    }

    /// The rect painted when the box is drawn over `rect`: grown by the expand margins and, for
    /// a flat box with a shadow, merged with the shadow's rect.
    pub fn draw_rect(&self, rect: [f32; 4]) -> [f32; 4] {
        match self {
            StyleBox::Flat(b) => {
                let r = grow_sides(rect, b.expand_margins);
                if b.shadow_size <= 0 {
                    return r;
                }
                let s = b.shadow_size as f32;
                let sh = [
                    r[0] - s + b.shadow_offset[0],
                    r[1] - s + b.shadow_offset[1],
                    r[2] + 2.0 * s,
                    r[3] + 2.0 * s,
                ];
                let (x, y) = (r[0].min(sh[0]), r[1].min(sh[1]));
                [
                    x,
                    y,
                    (r[0] + r[2]).max(sh[0] + sh[2]) - x,
                    (r[1] + r[3]).max(sh[1] + sh[3]) - y,
                ]
            }
            StyleBox::Texture(b) => grow_sides(rect, b.expand_margins),
            _ => rect,
        }
    }
}

// ---- painting ----

/// Godot's `is_zero_approx` tolerance.
const EPSILON: f32 = 0.00001;

/// Godot's `adapt_values`: values `a` and `b` (opposite borders, adjacent radii) scaled down
/// together to fit `total`, each at most its maximum and at most what an earlier fit allowed.
fn adapt(a: usize, b: usize, out: &mut [f32; 4], values: &[f32; 4], total: f32, max: [f32; 2]) {
    let factor = (total / (values[a] + values[b])).min(1.0);
    out[a] = (values[a] * factor).min(max[0]).min(out[a]);
    out[b] = (values[b] * factor).min(max[1]).min(out[b]);
}

impl Painter<'_> {
    /// Paints style box entity `e` over `rect`.
    pub(crate) fn style_box(&mut self, e: Option<Entity>, rect: [f32; 4]) {
        let Some(e) = e else { return };
        if !self.out.textures.contains(&e) {
            self.out.textures.push(e);
        }
        match StyleBox::get(self.registry, e) {
            Some(StyleBox::Flat(b)) => self.flat(&b, rect),
            Some(StyleBox::Texture(b)) => self.nine_patch(&b, rect),
            Some(StyleBox::Line(b)) => self.line_box(&b, rect),
            Some(StyleBox::Empty(_)) | None => {}
        }
    }

    fn line_box(&mut self, b: &UiStyleBoxLine, rect: [f32; 4]) {
        // Godot paints integer rects: the position and size truncate, then each grown end.
        let mut r = rect.map(f32::trunc);
        let (at, len, across) = if b.vertical { (1, 3, 2) } else { (0, 2, 3) };
        r[at] = (r[at] - b.grow_begin).trunc();
        r[len] = (r[len] + b.grow_begin + b.grow_end).trunc();
        r[across] = b.thickness as f32;
        let none = [0.0; 4];
        self.rounded_box(r, none, none, b.color, none, true, false);
    }

    fn nine_patch(&mut self, b: &UiStyleBoxTexture, rect: [f32; 4]) {
        let Some(t) = self.texture(b.texture) else {
            return;
        };
        let src = if b.region == [0.0; 4] {
            [0.0, 0.0, t.atlas[2], t.atlas[3]]
        } else {
            b.region
        };
        let modes = b.axis_stretch.map(|m| u32::from(m.min(AXIS_TILE_FIT)));
        let flags = modes[0] << pf::NINE_H_SHIFT
            | modes[1] << pf::NINE_V_SHIFT
            | if b.draw_center { pf::DRAW_CENTER } else { 0 };
        let rect = grow_sides(rect, b.expand_margins);
        let p = self.image(PrimKind::NinePatch, t, rect, src, b.modulate, flags);
        p.c1 = pack_color(b.texture_margins);
    }

    /// Godot's flat box as up to two primitives (shadow, then body); the shader cuts the
    /// contours Godot tessellates from the clamped radii and borders.
    fn flat(&mut self, b: &UiStyleBoxFlat, rect: [f32; 4]) {
        let borders = b.border_widths.map(|w| w.max(0) as f32);
        let radii = b.corner_radii.map(|r| r.max(0) as f32);
        let bordered = borders.iter().any(|&w| w > 0.0);
        let shadow = b.shadow_size > 0;
        if !bordered && !b.draw_center && !shadow {
            return;
        }
        let style = grow_sides(rect, b.expand_margins);
        if style[2].abs() < EPSILON || style[3].abs() < EPSILON {
            return;
        }
        let rounded = radii.iter().any(|&r| r > 0.0);
        let skewed = b.skew.iter().any(|s| s.abs() >= EPSILON);
        let aa = (rounded || skewed) && b.anti_aliasing;
        let (w, h) = (style[2].max(0.0), style[3].max(0.0));
        let mut fit = [1e6; 4];
        adapt(SIDE_TOP, SIDE_BOTTOM, &mut fit, &borders, h, [h, h]);
        adapt(SIDE_LEFT, SIDE_RIGHT, &mut fit, &borders, w, [w, w]);
        let mut r = [1e6; 4];
        let (tall, wide) = (
            [h - fit[SIDE_BOTTOM], h - fit[SIDE_TOP]],
            [w - fit[SIDE_RIGHT], w - fit[SIDE_LEFT]],
        );
        adapt(1, 2, &mut r, &radii, h, tall);
        adapt(0, 3, &mut r, &radii, h, tall);
        adapt(0, 1, &mut r, &radii, w, wide);
        adapt(3, 2, &mut r, &radii, w, wide);
        let detail = (b.corner_detail.clamp(1, 20) as u32) << pf::DETAIL_SHIFT;
        let center = if b.draw_center { pf::DRAW_CENTER } else { 0 };
        if shadow {
            let at = [
                style[0] + b.shadow_offset[0],
                style[1] + b.shadow_offset[1],
                style[2],
                style[3],
            ];
            self.skewed(b.skew, at, |p| {
                let s = p.prim(PrimKind::StyleBox, pf::STYLE_SHADOW | detail | center);
                (s.rect, s.p0, s.c0) = (at, r, pack_color(b.shadow_color));
                s.extra = (b.shadow_size as f32).to_bits();
            });
        }
        if !bordered && !b.draw_center {
            return;
        }
        let aa_size = b.aa_size.clamp(0.01, 10.0);
        // Godot skews about the centre of the box less its anti-aliased bordered edges.
        // shortcut: assumes one physical pixel per unit there; exact at root scale 1.
        let inset = borders.map(|w| if aa && w > 0.0 { aa_size } else { 0.0 });
        let reference = grow_sides(style, inset.map(|v| -v));
        let blend = if b.border_blend && bordered {
            pf::BORDER_BLEND
        } else {
            0
        };
        let flags = detail | center | blend | if aa { pf::AA } else { 0 };
        self.skewed(b.skew, reference, |p| {
            let s = p.prim(PrimKind::StyleBox, flags);
            (s.rect, s.p0, s.p1) = (style, r, fit);
            (s.c0, s.c1) = (pack_color(b.bg_color), pack_color(b.border_color));
            s.extra = aa_size.to_bits();
        });
    }

    /// Runs `f` with the drawing sheared by `skew` about the centre of `rect`, as Godot moves
    /// each vertex: x - skew.x (y - centre.y), y - skew.y (x - centre.x).
    fn skewed(&mut self, skew: [f32; 2], rect: [f32; 4], f: impl FnOnce(&mut Self)) {
        if skew == [0.0; 2] {
            return f(self);
        }
        let c = [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5];
        let shear = [1.0, -skew[1], -skew[0], 1.0, skew[0] * c[1], skew[1] * c[0]];
        let current = match self.xform {
            0 => crate::IDENTITY,
            k => self.out.customs[k as usize - 1],
        };
        self.out.customs.push(crate::layout::mul(&current, &shear));
        let saved = std::mem::replace(&mut self.xform, self.out.customs.len() as u32);
        f(self);
        self.xform = saved;
    }
}
