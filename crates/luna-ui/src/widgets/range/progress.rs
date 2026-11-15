//! Progress bars (`progress_bar`; Godot's ProgressBar: a style box filled to the value, with
//! its percentage, or sweeping while indeterminate) and texture progress bars
//! (`texture_progress_bar`; Godot's TextureProgressBar: three textures, the middle one filled
//! in one of nine ways).

use luna_ecs::{Entity, Registry, component};

use super::*;
use crate::draw::{AxisMode, DrawList};
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, ThemeValue};
use crate::text::{ALIGN_H_CENTER, UiLabel, VALIGN_CENTER};

/// `UiProgress::fill_mode` and `UiTextureProgress::fill_mode` values (Godot's fill modes; the
/// progress bar has the first four, its begin and end following the layout direction).
pub const FILL_BEGIN_TO_END: u8 = 0;
pub const FILL_END_TO_BEGIN: u8 = 1;
pub const FILL_LEFT_TO_RIGHT: u8 = 0;
pub const FILL_RIGHT_TO_LEFT: u8 = 1;
pub const FILL_TOP_TO_BOTTOM: u8 = 2;
pub const FILL_BOTTOM_TO_TOP: u8 = 3;
pub const FILL_CLOCKWISE: u8 = 4;
pub const FILL_COUNTER_CLOCKWISE: u8 = 5;
pub const FILL_BILINEAR_LEFT_AND_RIGHT: u8 = 6;
pub const FILL_BILINEAR_TOP_AND_BOTTOM: u8 = 7;
pub const FILL_CLOCKWISE_AND_COUNTER_CLOCKWISE: u8 = 8;

/// Part name of a progress bar's percentage label.
pub const PERCENTAGE_PART: &str = "percentage";

/// The slowest sweep of an indeterminate progress bar, units per second.
const SWEEP_MIN_SPEED: f32 = 200.0;

component! {
    /// A progress bar over the node's `UiRange` (Godot's ProgressBar): the theme's `background`
    /// box, then its `fill` box as far as the value (`FILL_BEGIN_TO_END`, `_END_TO_BEGIN`,
    /// `_TOP_TO_BOTTOM`, `_BOTTOM_TO_TOP`), and the rounded percentage in the part label
    /// `percentage` while `show_percentage`. While `indeterminate` a fill twice the bar's
    /// thickness sweeps along it at least 200 units a second instead; `offset` is how far
    /// (written by `luna.ui`).
    pub struct UiProgress {
        pub offset: f32,
        pub fill_mode: u8,
        pub show_percentage: bool,
        pub indeterminate: bool,
    }
}

impl Default for UiProgress {
    fn default() -> Self {
        UiProgress {
            offset: 0.0,
            fill_mode: FILL_BEGIN_TO_END,
            show_percentage: true,
            indeterminate: false,
        }
    }
}

component! {
    /// A texture progress bar over the node's `UiRange` (Godot's TextureProgressBar): texture
    /// entity `under` at the origin, `progress` filled to the value by `fill_mode`
    /// (`FILL_*`, from `progress_offset`; the radial modes sweep `radial_fill_degrees` from
    /// `radial_initial_angle`, clockwise from the top, around the texture's centre moved by
    /// `radial_center_offset`), then `over`, each tinted. With `nine_patch_stretch` the
    /// textures stretch over the node keeping `stretch_margins` (left, top, right, bottom)
    /// unscaled. Set the angles with [`set_radial_initial_angle`] and [`set_fill_degrees`].
    pub struct UiTextureProgress {
        pub under: Option<Entity>,
        pub progress: Option<Entity>,
        pub over: Option<Entity>,
        #[color(srgb)] pub tint_under: [f32; 4],
        #[color(srgb)] pub tint_progress: [f32; 4],
        #[color(srgb)] pub tint_over: [f32; 4],
        pub progress_offset: [f32; 2],
        pub radial_center_offset: [f32; 2],
        pub radial_initial_angle: f32,
        pub radial_fill_degrees: f32,
        pub stretch_margins: [i32; 4],
        pub fill_mode: u8,
        pub nine_patch_stretch: bool,
    }
}

impl Default for UiTextureProgress {
    fn default() -> Self {
        UiTextureProgress {
            under: None,
            progress: None,
            over: None,
            tint_under: [1.0; 4],
            tint_progress: [1.0; 4],
            tint_over: [1.0; 4],
            progress_offset: [0.0; 2],
            radial_center_offset: [0.0; 2],
            radial_initial_angle: 0.0,
            radial_fill_degrees: 360.0,
            stretch_margins: [0; 4],
            fill_mode: FILL_LEFT_TO_RIGHT,
            nine_patch_stretch: false,
        }
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.register::<UiProgress>();
    registry.register::<UiTextureProgress>();
}

pub(super) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "progress_bar", "ProgressBar") {
        let place = UiPlace {
            size_flags: [SIZE_FILL, 0],
            ..UiPlace::default()
        };
        let range = UiRange {
            step: 0.01,
            ..UiRange::default()
        };
        registry.insert(e, (range, UiProgress::default(), place));
    }
    if let Some(e) = kinds::define(registry, "texture_progress_bar", "TextureProgressBar") {
        let mouse = UiMouse {
            filter: MOUSE_PASS,
            ..UiMouse::default()
        };
        registry.insert(e, (UiRange::default(), UiTextureProgress::default(), mouse));
    }
}

fn texture_progress(registry: &mut Registry, e: Entity) -> Result<UiTextureProgress, String> {
    registry
        .get::<UiTextureProgress>(e)
        .copied()
        .ok_or_else(|| format!("entity {} is no texture progress bar", e.to_bits()))
}

/// Sets where a texture progress bar's radial fill starts, in degrees clockwise from the top;
/// angles outside 0–360 wrap into it. A non-finite angle is an error and changes nothing.
pub fn set_radial_initial_angle(
    registry: &mut Registry,
    e: Entity,
    angle: f32,
) -> Result<(), String> {
    let t = texture_progress(registry, e)?;
    if !angle.is_finite() {
        return Err(format!("radial initial angle {angle} is not finite"));
    }
    let angle = if (0.0..=360.0).contains(&angle) {
        angle
    } else {
        let m = angle % 360.0;
        if m < 0.0 { m + 360.0 } else { m }
    };
    put(
        registry,
        e,
        UiTextureProgress {
            radial_initial_angle: angle,
            ..t
        },
    );
    Ok(())
}

/// Sets how many degrees a texture progress bar's full radial fill sweeps, within 0–360.
pub fn set_fill_degrees(registry: &mut Registry, e: Entity, degrees: f32) -> Result<(), String> {
    let t = texture_progress(registry, e)?;
    put(
        registry,
        e,
        UiTextureProgress {
            radial_fill_degrees: degrees.clamp(0.0, 360.0),
            ..t
        },
    );
    Ok(())
}

pub(super) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiProgress>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "background"),
                (DATA_STYLEBOX, "fill"),
                (DATA_FONT, "font"),
                (DATA_FONT_SIZE, "font_size"),
                (DATA_COLOR, "font_color"),
                (DATA_COLOR, "font_outline_color"),
                (DATA_CONSTANT, "outline_size"),
            ]
        })
}

/// The percentage label of progress bar `e`.
fn percentage(registry: &mut Registry, e: Entity) -> Option<Entity> {
    let part = registry.intern(PERCENTAGE_PART).0;
    tree::children(registry, e)
        .into_iter()
        .find(|&c| registry.get::<UiPart>(c).is_some_and(|p| p.part == part))
}

/// Godot's progress bar minimum: the larger box minimum, as tall as the background's minimum
/// plus a line of text while it shows the percentage, else at least 1 × 1.
pub(super) fn minimum(registry: &Registry, e: Entity, _: f32) -> [f32; 2] {
    let p = registry.get::<UiProgress>(e).unwrap();
    let (bg, fill) = (
        box_min(registry, e, "background"),
        box_min(registry, e, "fill"),
    );
    let mut m = [bg[0].max(fill[0]), bg[1].max(fill[1])];
    if p.show_percentage {
        // The label's minimum height is a line of the theme's font, as Godot's "100%" line.
        let part = registry.symbol(PERCENTAGE_PART).map_or(0, |s| s.0);
        let line = tree::children(registry, e)
            .into_iter()
            .find(|&c| registry.get::<UiPart>(c).is_some_and(|p| p.part == part))
            .and_then(|c| registry.get::<UiMeasure>(c))
            .map_or(0.0, |m| m.min[1]);
        m[1] = m[1].max(bg[1] + line);
    } else {
        m = m.map(|v| v.max(1.0));
    }
    m
}

/// Godot's texture progress bar minimum: the stretch margins with `nine_patch_stretch`, else
/// the largest texture, at least 1 × 1.
pub(super) fn texture_minimum(registry: &Registry, e: Entity, _: f32) -> [f32; 2] {
    let t = registry.get::<UiTextureProgress>(e).unwrap();
    if t.nine_patch_stretch {
        let m = t.stretch_margins;
        return [(m[0] + m[2]) as f32, (m[1] + m[3]) as f32];
    }
    [t.under, t.progress, t.over]
        .into_iter()
        .flatten()
        .map(|x| texture_size(registry, Some(x)))
        .fold([1.0; 2], |a, s| [a[0].max(s[0]), a[1].max(s[1])])
}

/// The percentage Godot shows: the value's share of the range (log scale with `exp_ratio`),
/// clamped unless greater or lesser values are allowed, rounded.
fn percent_of(r: &UiRange) -> i64 {
    let ratio = if approx(r.max, r.min) {
        1.0
    } else {
        let p = match r.exp().filter(|_| r.value >= 0.0) {
            Some((lo, hi)) => {
                let v = if r.value == 0.0 {
                    0.0
                } else {
                    r.value.ln() / 2f64.ln()
                };
                (v - lo) / (hi - lo)
            }
            None => (r.value - r.min) / (r.max - r.min),
        };
        let lo = if r.allow_lesser { p } else { 0.0 };
        let hi = if r.allow_greater { p } else { 1.0 };
        clamp(p, lo, hi)
    };
    (ratio * 100.0).round() as i64
}

/// Advances indeterminate sweeps and keeps each progress bar's percentage label.
pub(super) fn sync(registry: &mut Registry) {
    let core = registry.find_singleton(luna_ecs::CORE);
    let dt = core
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.delta) as f32;
    for (e, p) in all::<UiProgress>(registry) {
        if registry.get::<UiNode>(e).is_none() {
            continue;
        }
        let size = size_of(registry, e);
        let mut offset = 0.0;
        if p.indeterminate {
            offset = p.offset;
            if visible(registry, e) {
                offset += dt * SWEEP_MIN_SPEED.max(size[0].max(size[1]) / 2.0);
            }
            let fill = size[0].min(size[1]) * 2.0;
            let back = p.fill_mode == if is_rtl(registry, e) { 0 } else { 1 };
            let (len, wrapped) = match p.fill_mode {
                FILL_BEGIN_TO_END | FILL_END_TO_BEGIN => (size[0], if back { -fill } else { 0.0 }),
                FILL_TOP_TO_BOTTOM => (size[1], 0.0),
                _ => (size[1], -fill),
            };
            if offset > len + fill {
                offset = wrapped;
            }
        }
        put(registry, e, UiProgress { offset, ..p });
        label(registry, e, &p);
    }
}

/// Spawns or updates progress bar `e`'s percentage label: centred over the bar, in the bar's
/// theme font and colours, empty while indeterminate, hidden without `show_percentage`.
fn label(registry: &mut Registry, e: Entity, p: &UiProgress) {
    let l = match percentage(registry, e) {
        Some(l) => l,
        None => {
            let Ok(l) = spawn(registry, "label", Some(e)) else {
                return;
            };
            registry.get_mut::<UiNode>(l).unwrap().flags |= NODE_PART;
            let part = registry.intern(PERCENTAGE_PART).0;
            let place = UiPlace {
                anchors: [0.0, 0.0, 1.0, 1.0],
                ..*registry.get::<UiPlace>(l).unwrap()
            };
            let label = UiLabel {
                h_align: ALIGN_H_CENTER,
                v_align: VALIGN_CENTER,
                ..UiLabel::default()
            };
            registry.insert(
                l,
                (
                    UiPart {
                        owner: Some(e),
                        part,
                    },
                    place,
                    label,
                ),
            );
            l
        }
    };
    let canvas = *registry.get::<UiCanvas>(l).unwrap();
    put(
        registry,
        l,
        UiCanvas {
            visible: p.show_percentage,
            ..canvas
        },
    );
    match model(registry, e) {
        Ok(r) if !p.indeterminate => {
            let percent = luna_i18n::msg("ui.progress.percent");
            text::set_text(
                registry,
                l,
                percent.with(luna_i18n::args! { value: percent_of(&r) }),
            );
        }
        _ if !text::shown(registry, l).is_empty() => {
            text::set_text(registry, l, "");
        }
        _ => {}
    }
    for (dt, name) in [
        (DATA_COLOR, "font_color"),
        (DATA_COLOR, "font_outline_color"),
        (DATA_CONSTANT, "outline_size"),
        (DATA_FONT, "font"),
        (DATA_FONT_SIZE, "font_size"),
    ] {
        let v: ThemeValue = value(registry, e, dt, name);
        let _ = style::set_override(registry, l, name, v);
    }
}

pub(super) fn draw(registry: &Registry, e: Entity, l: &mut DrawList) {
    if let Some(&p) = registry.get::<UiProgress>(e) {
        draw_bar(registry, e, &p, l);
    }
    if let Some(&t) = registry.get::<UiTextureProgress>(e) {
        draw_textures(registry, e, &t, l);
    }
}

/// Godot's progress bar drawing (the percentage is the part label's).
fn draw_bar(registry: &Registry, e: Entity, p: &UiProgress, l: &mut DrawList) {
    let size = size_of(registry, e);
    if let Some((b, _)) = style_box(registry, e, "background") {
        l.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    let Some((fill, fill_box)) = style_box(registry, e, "fill") else {
        return;
    };
    let back = p.fill_mode == if is_rtl(registry, e) { 0 } else { 1 };
    if p.indeterminate {
        let len = size[0].min(size[1]) * 2.0;
        let r = match p.fill_mode {
            FILL_BEGIN_TO_END | FILL_END_TO_BEGIN => {
                let x = if back {
                    size[0] - p.offset
                } else {
                    p.offset - len
                };
                [x, 0.0, len, size[1]]
            }
            FILL_TOP_TO_BOTTOM => [0.0, p.offset - len, size[0], len],
            _ => [0.0, size[1] - p.offset, size[0], len],
        };
        // Within the bar.
        let (x0, y0) = (r[0].max(0.0), r[1].max(0.0));
        let (x1, y1) = ((r[0] + r[2]).min(size[0]), (r[1] + r[3]).min(size[1]));
        if x1 > x0 && y1 > y0 {
            l.style_box(fill, [x0, y0, x1 - x0, y1 - y0]);
        }
        return;
    }
    // Godot takes the ratio in single precision.
    let r = model(registry, e).map_or(0.0, |m| m.ratio()) as f32;
    let fm = fill_box.min_size();
    let vertical = matches!(p.fill_mode, FILL_TOP_TO_BOTTOM | FILL_BOTTOM_TO_TOP);
    let a = vertical as usize;
    let mp = fm[a] as i32;
    let filled = (r * (size[a] - mp as f32)).round() as i32;
    if filled <= 0 {
        return;
    }
    let rest = ((1.0 - r) * (size[a] - mp as f32)).round();
    let from_end = if vertical {
        p.fill_mode == FILL_BOTTOM_TO_TOP
    } else {
        back
    };
    let start = if from_end { rest } else { 0.0 };
    let len = filled as f32 + fm[a];
    let rect = if vertical {
        [0.0, start, size[0], len]
    } else {
        [start, 0.0, len, size[1]]
    };
    l.style_box(fill, rect);
}

/// Godot's `unit_val_to_uv`: the point of the texture's unit square where the ray from
/// `center` at turn `val` (0 up, clockwise) leaves it.
fn unit_val_to_uv(mut val: f32, center: [f32; 2]) -> [f32; 2] {
    if val < 0.0 {
        val += 1.0;
    }
    if val > 1.0 {
        val -= 1.0;
    }
    let p = center;
    let angle = val * std::f32::consts::TAU - std::f32::consts::PI * 0.5;
    let mut dir = [angle.cos(), angle.sin()];
    let mut t1 = 1.0f32;
    for edge in 0..4 {
        let (cq, cp);
        match edge {
            0 if dir[0] <= 0.0 => {
                cq = p[0];
                dir[0] *= 2.0 * cq;
                cp = -dir[0];
            }
            1 if dir[0] >= 0.0 => {
                cq = 1.0 - p[0];
                dir[0] *= 2.0 * cq;
                cp = dir[0];
            }
            2 if dir[1] <= 0.0 => {
                cq = p[1];
                dir[1] *= 2.0 * cq;
                cp = -dir[1];
            }
            3 if dir[1] >= 0.0 => {
                cq = 1.0 - p[1];
                dir[1] *= 2.0 * cq;
                cp = dir[1];
            }
            _ => continue,
        }
        let cr = cq / cp;
        if cr >= 0.0 && cr < t1 {
            t1 = cr;
        }
    }
    [p[0] + t1 * dir[0], p[1] + t1 * dir[1]]
}

/// The polygon a radial fill of `t` draws for `val` turns (0–1) of a progress texture of size
/// `texture` drawn at size `s`: points from `progress_offset` and their texture coordinates
/// (0–1), the centre last; empty when nothing shows.
pub fn radial(
    t: &UiTextureProgress,
    val: f32,
    texture: [f32; 2],
    s: [f32; 2],
) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let center = std::array::from_fn(|i| {
        ((texture[i] / 2.0 + t.radial_center_offset[i]) / texture[i]).clamp(0.0, 1.0)
    });
    let direction = if t.fill_mode == FILL_COUNTER_CLOCKWISE {
        -1.0
    } else {
        1.0
    };
    let start = if t.fill_mode == FILL_CLOCKWISE_AND_COUNTER_CLOCKWISE {
        t.radial_initial_angle / 360.0 - val / 2.0
    } else {
        t.radial_initial_angle / 360.0
    };
    let end = start + direction * val;
    let (from, to) = (start.min(end), start.max(end));
    let mut pts = vec![from];
    // The corners of the square between the ends.
    let mut corner = (from * 4.0 + 0.5).floor() * 0.25 + 0.125;
    while corner < to {
        pts.push(corner);
        corner += 0.25;
    }
    pts.push(to);
    let o = t.progress_offset;
    let (mut points, mut uvs) = (vec![], vec![]);
    for f in pts {
        let uv = unit_val_to_uv(f, center);
        if uvs.contains(&uv) {
            continue;
        }
        points.push([o[0] + uv[0] * s[0], o[1] + uv[1] * s[1]]);
        uvs.push(uv);
    }
    if points.len() < 2 {
        return (vec![], vec![]);
    }
    points.push([o[0] + s[0] * center[0], o[1] + s[1] * center[1]]);
    uvs.push(center);
    (points, uvs)
}

/// Godot's TextureProgressBar drawing: under, progress, over.
fn draw_textures(registry: &Registry, e: Entity, t: &UiTextureProgress, l: &mut DrawList) {
    let size = size_of(registry, e);
    let ratio = model(registry, e).map_or(0.0, |m| m.ratio());
    let plain = |l: &mut DrawList, tex: Option<Entity>, tint| {
        let Some(x) = tex else { return };
        if t.nine_patch_stretch {
            nine_patch(registry, t, x, false, t.fill_mode, 1.0, tint, size, l);
        } else {
            l.texture(x, [0.0; 2], tint);
        }
    };
    plain(l, t.under, t.tint_under);
    if let Some(p) = t.progress {
        let radial_mode = matches!(
            t.fill_mode,
            FILL_CLOCKWISE | FILL_COUNTER_CLOCKWISE | FILL_CLOCKWISE_AND_COUNTER_CLOCKWISE
        );
        let tex = texture_size(registry, Some(p));
        if t.nine_patch_stretch && !radial_mode {
            nine_patch(
                registry,
                t,
                p,
                true,
                t.fill_mode,
                ratio,
                t.tint_progress,
                size,
                l,
            );
        } else if radial_mode {
            let s = if t.nine_patch_stretch { size } else { tex };
            let val = (ratio * t.radial_fill_degrees as f64 / 360.0) as f32;
            let o = t.progress_offset;
            if val == 1.0 {
                let src = [0.0, 0.0, tex[0], tex[1]];
                let rect = [o[0], o[1], s[0], s[1]];
                l.texture_rect_region(p, rect, src, t.tint_progress, false, true);
            } else if val != 0.0 {
                let (points, uvs) = radial(t, val, tex, s);
                if !points.is_empty() {
                    l.polygon(&points, &[t.tint_progress], &uvs, Some(p));
                }
            }
        } else {
            let r = ratio as f32;
            let [w, h] = tex;
            let src = match t.fill_mode {
                FILL_RIGHT_TO_LEFT => [w - w * r, 0.0, w * r, h],
                FILL_TOP_TO_BOTTOM => [0.0, 0.0, w, h * r],
                FILL_BOTTOM_TO_TOP => [0.0, h - h * r, w, h * r],
                FILL_BILINEAR_LEFT_AND_RIGHT => [w / 2.0 - w * r / 2.0, 0.0, w * r, h],
                FILL_BILINEAR_TOP_AND_BOTTOM => [0.0, h / 2.0 - h * r / 2.0, w, h * r],
                _ => [0.0, 0.0, w * r, h],
            };
            let o = t.progress_offset;
            let rect = [o[0] + src[0], o[1] + src[1], src[2], src[3]];
            l.texture_rect_region(p, rect, src, t.tint_progress, false, true);
        }
    }
    plain(l, t.over, t.tint_over);
}

/// Godot's `draw_nine_patch_stretched`: texture `x` stretched over the node keeping the stretch
/// margins, filled to `ratio` along the fill mode's axis (the middle section shrinks first).
#[allow(clippy::too_many_arguments)]
fn nine_patch(
    registry: &Registry,
    t: &UiTextureProgress,
    x: Entity,
    is_progress: bool,
    mode: u8,
    ratio: f64,
    tint: [f32; 4],
    size: [f32; 2],
    l: &mut DrawList,
) {
    let tex = texture_size(registry, Some(x)).map(f64::from);
    let m = t.stretch_margins.map(f64::from);
    let (mut tl, mut br) = ([m[0], m[1]], [m[2], m[3]]);
    let mut src = [0.0, 0.0, tex[0], tex[1]];
    let mut dst = [0.0, 0.0, size[0] as f64, size[1] as f64];
    if ratio < 1.0 {
        let vertical = matches!(
            mode,
            FILL_TOP_TO_BOTTOM | FILL_BOTTOM_TO_TOP | FILL_BILINEAR_TOP_AND_BOTTOM
        );
        let a = vertical as usize;
        let linear = mode <= FILL_BOTTOM_TO_TOP;
        let bilinear = matches!(
            mode,
            FILL_BILINEAR_LEFT_AND_RIGHT | FILL_BILINEAR_TOP_AND_BOTTOM
        );
        if linear || bilinear {
            let swapped = matches!(mode, FILL_RIGHT_TO_LEFT | FILL_BOTTOM_TO_TOP);
            let total = dst[2 + a];
            let mut width_texture = tex[a];
            let (mut first, mut last) = if swapped {
                (br[a], tl[a])
            } else {
                (tl[a], br[a])
            };
            let filled = total * ratio;
            let mut middle = (width_texture - first - last).max(0.0);
            let max_middle_texture = middle;
            let max_middle_real = (total - (first + last)).max(0.0);
            if bilinear {
                last = (last - (total - filled) * 0.5).max(0.0);
                first = (first - (total - filled) * 0.5).max(0.0);
                let real_middle = filled - first - last;
                middle *= max_middle_real.min(real_middle) / max_middle_real;
            } else {
                middle *= ((filled - first).max(0.0) / (total - first - last).max(1.0)).min(1.0);
                last = (last - (total - filled)).max(0.0);
                first = first.min(filled);
            }
            width_texture = width_texture.min(first + middle + last);
            if bilinear {
                let center = (total * 0.5 - tl[a]) / max_middle_real * max_middle_texture + tl[a];
                // Godot tests the vertical margins here for both bilinear modes.
                let drift = if br[1] != tl[1] {
                    (src[2 + a] * 0.5 - center) * (last - first) / (br[a] - tl[a])
                } else {
                    0.0
                };
                src[a] += center + drift - width_texture * 0.5;
                src[2 + a] = width_texture;
                dst[a] += (total - filled) * 0.5;
                dst[2 + a] = filled;
                tl[a] = first;
                br[a] = last;
            } else {
                if swapped {
                    src[a] += src[2 + a] - width_texture;
                    dst[a] += total - filled;
                    tl[a] = last;
                    br[a] = first;
                } else {
                    tl[a] = first;
                    br[a] = last;
                }
                src[2 + a] = width_texture;
                dst[2 + a] = filled;
            }
        }
    }
    if is_progress {
        dst[0] += t.progress_offset[0] as f64;
        dst[1] += t.progress_offset[1] as f64;
    }
    let f = |v: [f64; 4]| v.map(|x| x as f32);
    l.nine_patch(
        x,
        f(dst),
        f(src),
        f([tl[0], tl[1], br[0], br[1]]),
        tint,
        [AxisMode::Stretch; 2],
        true,
    );
}
