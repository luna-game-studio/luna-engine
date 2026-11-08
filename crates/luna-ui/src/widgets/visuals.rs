//! Static visuals: panels, colour rects, reference rects, separators, nine-patch rects and
//! texture rects. Each draws from its component (and theme items) under the node's own drawing;
//! separators, nine-patch rects and texture rects have a content minimum.

use luna_ecs::{Entity, World, component};

use crate::draw::{AxisMode, DrawList, UiTexture};
use crate::layout::MeasureFn;
use crate::style::{DATA_CONSTANT, DATA_STYLEBOX, StyleBox, value};
use crate::*;

/// `UiTextureRect::expand_mode` values: what the texture asks of the minimum size.
pub const EXPAND_KEEP_SIZE: u8 = 0;
pub const EXPAND_IGNORE_SIZE: u8 = 1;
pub const EXPAND_FIT_WIDTH: u8 = 2;
pub const EXPAND_FIT_WIDTH_PROPORTIONAL: u8 = 3;
pub const EXPAND_FIT_HEIGHT: u8 = 4;
pub const EXPAND_FIT_HEIGHT_PROPORTIONAL: u8 = 5;

/// `UiTextureRect::stretch_mode` values: how the texture fills the rect.
pub const STRETCH_SCALE: u8 = 0;
pub const STRETCH_TILE: u8 = 1;
pub const STRETCH_KEEP: u8 = 2;
pub const STRETCH_KEEP_CENTERED: u8 = 3;
pub const STRETCH_KEEP_ASPECT: u8 = 4;
pub const STRETCH_KEEP_ASPECT_CENTERED: u8 = 5;
pub const STRETCH_KEEP_ASPECT_COVERED: u8 = 6;

component! {
    /// Draws the theme's `panel` style box over the node.
    pub struct UiPanel {}
}

component! {
    /// Fills the node with `color`.
    pub struct UiColorRect { pub color: [f32; 4] }
}

component! {
    /// Outlines the node with `border_color`, `border_width` wide (below 0 draws as 0), unless
    /// `editor_only`.
    pub struct UiReferenceRect {
        pub border_color: [f32; 4],
        pub border_width: f32,
        pub editor_only: bool,
    }
}

component! {
    /// A line across the node (down it when `vertical`): the theme's `separator` style box in a
    /// centred strip as thick as the box's minimum size; `separation` is the minimum thickness.
    pub struct UiSeparator { pub vertical: bool }
}

component! {
    /// A nine-patch of texture entity `texture`: `region` in texels (all zero = the whole
    /// texture), `patch_margins` (left, top, right, bottom) drawn unscaled and making the
    /// minimum size, the middle bands stretched or tiled per axis (`style::AXIS_*`, horizontal
    /// then vertical). Change the texture with [`set_nine_patch_texture`] to emit
    /// `texture_changed`.
    pub struct UiNinePatch {
        pub texture: Option<Entity>,
        pub region: [f32; 4],
        pub patch_margins: [i32; 4],
        pub axis_stretch: [u8; 2],
        pub draw_center: bool,
    }
}

component! {
    /// Draws texture entity `texture`: `expand_mode` (`EXPAND_*`) sets the minimum size,
    /// `stretch_mode` (`STRETCH_*`) the drawn rect; flips mirror it in place.
    #[derive(Default)]
    pub struct UiTextureRect {
        pub texture: Option<Entity>,
        pub expand_mode: u8,
        pub stretch_mode: u8,
        pub flip_h: bool,
        pub flip_v: bool,
    }
}

impl Default for UiColorRect {
    fn default() -> Self {
        UiColorRect { color: [1.0; 4] }
    }
}

impl Default for UiReferenceRect {
    fn default() -> Self {
        UiReferenceRect {
            border_color: [1.0, 0.0, 0.0, 1.0],
            border_width: 1.0,
            editor_only: true,
        }
    }
}

impl Default for UiNinePatch {
    fn default() -> Self {
        UiNinePatch {
            texture: None,
            region: [0.0; 4],
            patch_margins: [0; 4],
            axis_stretch: [style::AXIS_STRETCH; 2],
            draw_center: true,
        }
    }
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiPanel>();
    world.register::<UiColorRect>();
    world.register::<UiReferenceRect>();
    world.register::<UiSeparator>();
    world.register::<UiNinePatch>();
    world.register::<UiTextureRect>();
}

/// Defines the kinds `panel`, `color_rect`, `reference_rect`, `texture_rect`,
/// `nine_patch_rect`, `hseparator` and `vseparator` when they are missing.
pub(crate) fn define_kinds(world: &mut World) {
    let mouse = |filter| UiMouse {
        filter,
        ..UiMouse::default()
    };
    if let Some(e) = kinds::define(world, "panel", "Panel") {
        world.insert(e, (UiPanel {},));
    }
    if let Some(e) = kinds::define(world, "color_rect", "ColorRect") {
        world.insert(e, (UiColorRect::default(),));
    }
    if let Some(e) = kinds::define(world, "reference_rect", "ReferenceRect") {
        world.insert(e, (UiReferenceRect::default(),));
    }
    if let Some(e) = kinds::define(world, "texture_rect", "TextureRect") {
        world.insert(e, (UiTextureRect::default(), mouse(MOUSE_PASS)));
    }
    if let Some(e) = kinds::define(world, "nine_patch_rect", "NinePatchRect") {
        world.insert(e, (UiNinePatch::default(), mouse(MOUSE_IGNORE)));
    }
    for (name, class, vertical) in [
        ("hseparator", "HSeparator", false),
        ("vseparator", "VSeparator", true),
    ] {
        if let Some(e) = kinds::define(world, name, class) {
            world.insert(e, (UiSeparator { vertical },));
        }
    }
}

/// The theme items the visuals read, when `e` is a panel or a separator.
pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    if world.get::<UiPanel>(e).is_some() {
        Some(&[(DATA_STYLEBOX, "panel")])
    } else if world.get::<UiSeparator>(e).is_some() {
        Some(&[(DATA_CONSTANT, "separation"), (DATA_STYLEBOX, "separator")])
    } else {
        None
    }
}

/// Sets a nine-patch rect's texture; a different texture (none included) emits
/// `texture_changed`.
pub fn set_nine_patch_texture(
    world: &mut World,
    e: Entity,
    texture: Option<Entity>,
) -> Result<(), String> {
    let p = world
        .get::<UiNinePatch>(e)
        .ok_or_else(|| format!("entity {} is no nine-patch rect", e.to_bits()))?;
    if p.texture == texture {
        return Ok(());
    }
    world.get_mut::<UiNinePatch>(e).unwrap().texture = texture;
    let ev = events::event(world, "texture_changed", events::CAUSE_API, e);
    events::emit(world, ev, &[]);
    Ok(())
}

/// The size of texture `t` in texels; `None` without a texture or for an empty one.
fn texture_size(world: &World, t: Option<Entity>) -> Option<[f32; 2]> {
    let t = world.get::<UiTexture>(t?)?;
    (t.width > 0 && t.height > 0).then_some([t.width as f32, t.height as f32])
}

fn size_of(world: &World, e: Entity) -> [f32; 2] {
    world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
}

fn nine_patch_min(world: &World, e: Entity, _: f32) -> [f32; 2] {
    let m = world.get::<UiNinePatch>(e).unwrap().patch_margins;
    [(m[0] + m[2]) as f32, (m[1] + m[3]) as f32]
}

fn separator_min(world: &World, e: Entity, _: f32) -> [f32; 2] {
    let sep = value(world, e, DATA_CONSTANT, "separation").int() as f32;
    if world.get::<UiSeparator>(e).unwrap().vertical {
        [sep, 3.0]
    } else {
        [3.0, sep]
    }
}

fn texture_rect_min(world: &World, e: Entity, width: f32) -> [f32; 2] {
    let r = world.get::<UiTextureRect>(e).unwrap();
    let Some(t) = texture_size(world, r.texture) else {
        return [0.0; 2];
    };
    let height = size_of(world, e)[1];
    match r.expand_mode {
        EXPAND_KEEP_SIZE => t,
        EXPAND_FIT_WIDTH => [height, 0.0],
        EXPAND_FIT_WIDTH_PROPORTIONAL => [height * (t[0] / t[1]), 0.0],
        EXPAND_FIT_HEIGHT => [0.0, width],
        EXPAND_FIT_HEIGHT_PROPORTIONAL => [0.0, width * (t[1] / t[0])],
        _ => [0.0; 2],
    }
}

/// The content minimum of a separator, nine-patch rect or texture rect.
pub(crate) fn measure_fn(world: &World, e: Entity) -> Option<MeasureFn> {
    let (min, height_for_width): (fn(&World, Entity, f32) -> [f32; 2], bool) =
        if world.get::<UiNinePatch>(e).is_some() {
            (nine_patch_min, false)
        } else if world.get::<UiSeparator>(e).is_some() {
            (separator_min, false)
        } else {
            let r = world.get::<UiTextureRect>(e)?;
            let fit_height = matches!(
                r.expand_mode,
                EXPAND_FIT_HEIGHT | EXPAND_FIT_HEIGHT_PROPORTIONAL
            );
            (texture_rect_min, fit_height)
        };
    Some(MeasureFn {
        min,
        height_for_width,
    })
}

/// Whether `e`'s minimum width follows its height (a texture rect fitting its width), so a new
/// height measures it again.
pub(crate) fn width_for_height(world: &World, e: Entity) -> bool {
    world.get::<UiTextureRect>(e).is_some_and(|r| {
        matches!(
            r.expand_mode,
            EXPAND_FIT_WIDTH | EXPAND_FIT_WIDTH_PROPORTIONAL
        )
    })
}

/// Whether `e` is a static visual (its drawing follows its size).
pub(crate) fn draws(world: &World, e: Entity) -> bool {
    world.get::<UiPanel>(e).is_some()
        || world.get::<UiColorRect>(e).is_some()
        || world.get::<UiReferenceRect>(e).is_some()
        || world.get::<UiSeparator>(e).is_some()
        || world.get::<UiNinePatch>(e).is_some()
        || world.get::<UiTextureRect>(e).is_some()
}

fn style_box(world: &World, e: Entity, name: &str) -> Option<(Entity, StyleBox)> {
    let b = value(world, e, DATA_STYLEBOX, name).entity()?;
    Some((b, StyleBox::get(world, b)?))
}

/// What a static visual draws under the node's own drawing, as `draw` blob bytes.
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    if world.get::<UiNode>(e).is_none() {
        return vec![];
    }
    let size = size_of(world, e);
    let full = [0.0, 0.0, size[0], size[1]];
    let mut l = DrawList::new();
    if world.get::<UiPanel>(e).is_some()
        && let Some((b, _)) = style_box(world, e, "panel")
    {
        l.style_box(b, full);
    }
    if let Some(c) = world.get::<UiColorRect>(e) {
        l.rect(full, c.color, true, -1.0, false);
    }
    if let Some(r) = world.get::<UiReferenceRect>(e).filter(|r| !r.editor_only) {
        l.rect(full, r.border_color, false, r.border_width.max(0.0), false);
    }
    if let Some(s) = world.get::<UiSeparator>(e)
        && let Some((b, sb)) = style_box(world, e, "separator")
    {
        // Integer sizes, as Godot's.
        let (size, ss) = (size.map(|v| v as i32), sb.min_size().map(|v| v as i32));
        let strip = if s.vertical {
            [(size[0] - ss[0]) / 2, 0, ss[0], size[1]]
        } else {
            [0, (size[1] - ss[1]) / 2, size[0], ss[1]]
        };
        l.style_box(b, strip.map(|v| v as f32));
    }
    if let Some(p) = world.get::<UiNinePatch>(e)
        && let (Some(t), Some(ts)) = (p.texture, texture_size(world, p.texture))
    {
        let src = if p.region == [0.0; 4] {
            [0.0, 0.0, ts[0], ts[1]]
        } else {
            p.region
        };
        let axis = p.axis_stretch.map(|m| match m {
            0 => AxisMode::Stretch,
            1 => AxisMode::Tile,
            _ => AxisMode::TileFit,
        });
        let margins = p.patch_margins.map(|m| m as f32);
        l.nine_patch(t, full, src, margins, [1.0; 4], axis, p.draw_center);
    }
    if let Some(r) = world.get::<UiTextureRect>(e)
        && let (Some(t), Some(ts)) = (r.texture, texture_size(world, r.texture))
    {
        texture_rect(&mut l, r, t, ts, size);
    }
    l.to_bytes()
}

/// Godot's `TextureRect` drawing, with its integer truncation in the aspect modes.
fn texture_rect(l: &mut DrawList, r: &UiTextureRect, t: Entity, tex: [f32; 2], size: [f32; 2]) {
    let (mut offset, mut dst, mut region) = ([0.0f32; 2], size, [0.0f32; 4]);
    match r.stretch_mode {
        STRETCH_KEEP => dst = tex,
        STRETCH_KEEP_CENTERED => {
            offset = [(size[0] - tex[0]) / 2.0, (size[1] - tex[1]) / 2.0];
            dst = tex;
        }
        STRETCH_KEEP_ASPECT | STRETCH_KEEP_ASPECT_CENTERED => {
            let (tw, th) = (tex[0] as i32, tex[1] as i32);
            let mut w = (tw as f32 * size[1] / th as f32) as i32;
            let mut h = size[1] as i32;
            if w as f32 > size[0] {
                w = size[0] as i32;
                h = th * w / tw;
            }
            if r.stretch_mode == STRETCH_KEEP_ASPECT_CENTERED {
                offset = [(size[0] - w as f32) / 2.0, (size[1] - h as f32) / 2.0];
            }
            dst = [w as f32, h as f32];
        }
        STRETCH_KEEP_ASPECT_COVERED => {
            let scale = (size[0] / tex[0]).max(size[1] / tex[1]);
            let pos = |i: usize| ((tex[i] * scale - size[i]) / scale).abs() / 2.0;
            region = [pos(0), pos(1), size[0] / scale, size[1] / scale];
        }
        _ => {}
    }
    // A flip mirrors in place: the draw ops span a negative size back from its start.
    for (axis, flip) in [r.flip_h, r.flip_v].into_iter().enumerate() {
        if flip {
            offset[axis] += dst[axis];
            dst[axis] = -dst[axis];
        }
    }
    let rect = [offset[0], offset[1], dst[0], dst[1]];
    if region[2] > 0.0 && region[3] > 0.0 {
        l.texture_rect_region(t, rect, region, [1.0; 4], false, true);
    } else {
        let tile = r.stretch_mode == STRETCH_TILE;
        l.texture_rect(t, rect, tile, [1.0; 4], false);
    }
}
