//! Style boxes: resource entities holding one of `UiStyleBoxEmpty`, `UiStyleBoxFlat`,
//! `UiStyleBoxTexture` or `UiStyleBoxLine`. Nodes draw them with `DrawList::style_box`; one box
//! shared by many nodes restyles them all when it changes.
//!
//! Margins and sides are ordered left, top, right, bottom; corners top-left, top-right,
//! bottom-right, bottom-left. A content margin below 0 is unset: the box's own margin (border
//! width, texture margin, half the line thickness, 0) applies instead.

use luna_ecs::{Entity, World, component};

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
        pub bg_color: [f32; 4],
        pub border_color: [f32; 4],
        pub shadow_color: [f32; 4],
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
        pub modulate: [f32; 4],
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
        pub color: [f32; 4],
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

pub(crate) fn register(world: &mut World) {
    world.register::<UiStyleBoxEmpty>();
    world.register::<UiStyleBoxFlat>();
    world.register::<UiStyleBoxTexture>();
    world.register::<UiStyleBoxLine>();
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
    pub fn get(world: &World, e: Entity) -> Option<StyleBox> {
        if let Some(b) = world.get::<UiStyleBoxFlat>(e) {
            Some(StyleBox::Flat(*b))
        } else if let Some(b) = world.get::<UiStyleBoxTexture>(e) {
            Some(StyleBox::Texture(*b))
        } else if let Some(b) = world.get::<UiStyleBoxLine>(e) {
            Some(StyleBox::Line(*b))
        } else {
            world.get::<UiStyleBoxEmpty>(e).map(|b| StyleBox::Empty(*b))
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
