//! Texture buttons (Godot's TextureButton): a texture per state placed by a stretch mode, and a
//! click mask (a bit map entity) that decides where the button can be hit.

use luna_ecs::{Entity, Registry, component};

use super::button::{DRAW_DISABLED, DRAW_HOVER, DRAW_NORMAL, draw_mode, is_pressed};
use super::visuals::{
    STRETCH_KEEP, STRETCH_KEEP_ASPECT, STRETCH_KEEP_ASPECT_CENTERED, STRETCH_KEEP_ASPECT_COVERED,
    STRETCH_KEEP_CENTERED, STRETCH_SCALE, STRETCH_TILE,
};
use crate::draw::{DrawList, UiTexture};
use crate::*;

/// Blob of a bit map: one byte per bit, rows top to bottom; nonzero is set.
pub const BITS_BLOB: &str = "luna-ui::bits";

component! {
    /// A button drawn from textures (Godot's TextureButton): one per state (none falls back as
    /// Godot's do), `focused` drawn over it while the focus shows; `click_mask` a `UiBitMap`
    /// whose set bits are the only places the button is hit; `stretch_mode` takes the texture
    /// rect's `STRETCH_*` values.
    pub struct UiTextureButton {
        pub normal: Option<Entity>,
        pub pressed: Option<Entity>,
        pub hover: Option<Entity>,
        pub disabled: Option<Entity>,
        pub focused: Option<Entity>,
        pub click_mask: Option<Entity>,
        pub stretch_mode: u8,
        pub ignore_texture_size: bool,
        pub flip_h: bool,
        pub flip_v: bool,
    }
}

impl Default for UiTextureButton {
    fn default() -> Self {
        UiTextureButton {
            normal: None,
            pressed: None,
            hover: None,
            disabled: None,
            focused: None,
            click_mask: None,
            stretch_mode: STRETCH_KEEP,
            ignore_texture_size: false,
            flip_h: false,
            flip_v: false,
        }
    }
}

component! {
    /// A bit map (Godot's BitMap) of `width` × `height` bits in its `BITS_BLOB`.
    #[derive(Default)]
    pub struct UiBitMap { pub width: u32, pub height: u32 }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiTextureButton>();
    registry.register::<UiBitMap>();
    registry.register_blob(BITS_BLOB);
}

/// Spawns a bit map of `size` from `bits`, one byte per bit (nonzero is set), rows top to
/// bottom.
pub fn spawn_bitmap(registry: &mut Registry, size: [u32; 2], bits: Vec<u8>) -> Entity {
    let id = registry.register_blob(BITS_BLOB);
    let e = registry.spawn((UiBitMap {
        width: size[0],
        height: size[1],
    },));
    registry.set_blob(e, id, bits);
    e
}

fn size_of(registry: &Registry, t: Option<Entity>) -> Option<[f32; 2]> {
    let t = registry.get::<UiTexture>(t?)?;
    Some([t.width as f32, t.height as f32])
}

fn mask_size(registry: &Registry, m: Option<Entity>) -> Option<[f32; 2]> {
    let m = registry.get::<UiBitMap>(m?)?;
    Some([m.width as f32, m.height as f32])
}

/// A texture button's content minimum: the size of its normal, pressed or hover texture or of
/// its mask, the first it has (Godot's `get_minimum_size`).
pub(crate) fn measure(registry: &Registry, e: Entity, _: f32) -> [f32; 2] {
    let Some(t) = registry
        .get::<UiTextureButton>(e)
        .filter(|t| !t.ignore_texture_size)
    else {
        return [0.0; 2];
    };
    let size = [t.normal, t.pressed, t.hover]
        .into_iter()
        .find(|t| t.is_some())
        .map_or_else(
            || mask_size(registry, t.click_mask),
            |t| size_of(registry, t),
        );
    size.unwrap_or_default().map(f32::abs)
}

/// Where a texture button's texture goes as its state shows it.
struct Placed {
    /// The texture drawn (none: only the focus texture or the mask gives the rect).
    texture: Option<Entity>,
    /// The texture's rect before flipping, and the region of it drawn.
    rect: [f32; 4],
    region: [f32; 4],
    tile: bool,
    focus: Option<Entity>,
}

fn state_texture(registry: &Registry, e: Entity, t: &UiTextureButton) -> Option<Entity> {
    match draw_mode(registry, e) {
        DRAW_NORMAL => t.normal,
        DRAW_HOVER => t
            .hover
            .or(t.pressed.filter(|_| is_pressed(registry, e)))
            .or(t.normal),
        DRAW_DISABLED => t.disabled.or(t.normal),
        _ => t.pressed.or(t.hover).or(t.normal),
    }
}

/// Godot's TextureButton draw geometry: the state's texture (or the focus texture, or the
/// mask) placed by the stretch mode in a node of `size`.
fn placed(registry: &Registry, e: Entity, size: [f32; 2]) -> Option<Placed> {
    let t = registry.get::<UiTextureButton>(e)?;
    let mut texture = state_texture(registry, e, t);
    let state = registry.get::<UiState>(e).map_or(0, |s| s.flags);
    let focus_shown = state & STATE_FOCUSED != 0 && state & STATE_FOCUS_VISIBLE != 0;
    let focus = t.focused.filter(|_| focus_shown);
    let focus_only = focus.is_some() && texture.is_none();
    let tex = if focus_only { focus } else { texture };
    let ts = size_of(registry, tex).or_else(|| mask_size(registry, t.click_mask))?;
    if focus_only {
        texture = None;
    }
    let (mut ofs, mut dst, mut region, mut tile) = ([0.0; 2], ts, [0.0, 0.0, ts[0], ts[1]], false);
    match t.stretch_mode {
        STRETCH_SCALE => dst = size,
        STRETCH_TILE => {
            dst = size;
            tile = true;
        }
        STRETCH_KEEP_CENTERED => ofs = [(size[0] - ts[0]) / 2.0, (size[1] - ts[1]) / 2.0],
        STRETCH_KEEP_ASPECT | STRETCH_KEEP_ASPECT_CENTERED => {
            let mut w = ts[0] * size[1] / ts[1];
            let mut h = size[1];
            if w > size[0] {
                w = size[0];
                h = ts[1] * w / ts[0];
            }
            if t.stretch_mode == STRETCH_KEEP_ASPECT_CENTERED {
                ofs = [(size[0] - w) / 2.0, (size[1] - h) / 2.0];
            }
            dst = [w, h];
        }
        STRETCH_KEEP_ASPECT_COVERED => {
            dst = size;
            let scale = (size[0] / ts[0]).max(size[1] / ts[1]);
            let pos = |i: usize| ((ts[i] * scale - size[i]) / scale).abs() / 2.0;
            region = [pos(0), pos(1), size[0] / scale, size[1] / scale];
        }
        _ => {}
    }
    Some(Placed {
        texture,
        rect: [ofs[0], ofs[1], dst[0], dst[1]],
        region,
        tile,
        focus,
    })
}

/// Whether `local` (in `e`'s rect space) hits texture button `e` through its click mask; none
/// when it has no mask (Godot's `TextureButton::has_point`).
pub(crate) fn mask_hit(registry: &Registry, e: Entity, local: [f32; 2]) -> Option<bool> {
    let t = registry.get::<UiTextureButton>(e)?;
    let m = t.click_mask?;
    let ms = mask_size(registry, Some(m))?;
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut p = local;
    let mut bounds = [0.0, 0.0, ms[0], ms[1]];
    let inside = |r: [f32; 4], p: [f32; 2]| {
        p[0] >= r[0] && p[1] >= r[1] && p[0] < r[0] + r[2] && p[1] < r[1] + r[3]
    };
    match placed(registry, e, size) {
        Some(pl) if pl.rect[2] > 0.0 && pl.rect[3] > 0.0 => {
            let r = pl.rect;
            if pl.tile {
                if inside(r, p) {
                    let cols = (r[2] / ms[0]).ceil() as i32;
                    let rows = (r[3] / ms[1]).ceil() as i32;
                    let col = (p[0] / ms[0]) as i32 % cols;
                    let row = (p[1] / ms[1]) as i32 % rows;
                    p = [p[0] - ms[0] * col as f32, p[1] - ms[1] * row as f32];
                }
            } else {
                let mut ofs = [r[0], r[1]];
                let mut scale = [ms[0] / r[2], ms[1] / r[3]];
                if t.stretch_mode == STRETCH_KEEP_ASPECT_COVERED {
                    let min = scale[0].min(scale[1]);
                    scale = [min; 2];
                    ofs = [ofs[0] - pl.region[0] / min, ofs[1] - pl.region[1] / min];
                }
                p = [(p[0] - ofs[0]) * scale[0], (p[1] - ofs[1]) * scale[1]];
                bounds = [
                    pl.region[0].max(0.0),
                    pl.region[1].max(0.0),
                    ms[0].min(pl.region[2]),
                    ms[1].min(pl.region[3]),
                ];
            }
        }
        // No rect yet: the mask at its own size.
        _ => {}
    }
    if !inside(bounds, p) {
        return Some(false);
    }
    let bits = registry
        .blob_id(BITS_BLOB)
        .and_then(|id| registry.blob(m, id));
    let i = p[1] as usize * ms[0] as usize + p[0] as usize;
    Some(bits.and_then(|b| b.get(i)).is_some_and(|&b| b != 0))
}

/// What texture button `e` draws: its state's texture, then the focus texture over it while
/// the focus shows.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let Some(t) = registry.get::<UiTextureButton>(e) else {
        return vec![];
    };
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let Some(pl) = placed(registry, e, size) else {
        return vec![];
    };
    let mut rect = pl.rect;
    // A negative size draws back from the corner, so the flipped texture stays in place.
    for (axis, flip) in [t.flip_h, t.flip_v].into_iter().enumerate() {
        if flip {
            rect[axis] += rect[axis + 2];
            rect[axis + 2] = -rect[axis + 2];
        }
    }
    let mut l = DrawList::new();
    if let Some(tex) = pl.texture {
        if pl.tile {
            l.texture_rect(tex, rect, true, [1.0; 4], false);
        } else {
            l.texture_rect_region(tex, rect, pl.region, [1.0; 4], false, true);
        }
    }
    if let Some(f) = pl.focus {
        l.texture_rect(f, rect, false, [1.0; 4], false);
    }
    l.to_bytes()
}
