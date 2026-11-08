//! Godot's flat style box tessellation, ported vertex for vertex as the oracle for the flat
//! box's geometry: the rings and fills Godot appends, in its order, with their vertices.

use luna_ui::style::UiStyleBoxFlat;

pub type V2 = [f32; 2];
type Rect = [f32; 4];

/// One `draw_rounded_rectangle` call: for a ring, `inner[i]` and `outer[i]` are the two ends of
/// the vertex pair `i` (colours `inner_color` and `outer_color`); a fill has only `inner`.
pub struct Ring {
    pub name: &'static str,
    pub inner: Vec<V2>,
    pub outer: Vec<V2>,
}

fn grow(r: Rect, l: f32, t: f32, ri: f32, b: f32) -> Rect {
    [r[0] - l, r[1] - t, r[2] + l + ri, r[3] + t + b]
}

fn inner_radius(style: Rect, inner: Rect, radius: [f32; 4]) -> [f32; 4] {
    let l = inner[0] - style[0];
    let t = inner[1] - style[1];
    let r = style[2] - inner[2] - l;
    let b = style[3] - inner[3] - t;
    [
        (radius[0] - t.min(l)).max(0.0),
        (radius[1] - t.min(r)).max(0.0),
        (radius[2] - b.min(r)).max(0.0),
        (radius[3] - b.min(l)).max(0.0),
    ]
}

fn corner_scale(style: Rect, inner: Rect, radius: [f32; 4]) -> [V2; 4] {
    let l = inner[0] - style[0];
    let t = inner[1] - style[1];
    let r = style[2] - inner[2] - l;
    let b = style[3] - inner[3] - t;
    let over = [
        -(0f32.min(inner[3] - radius[0] - radius[3])),
        -(0f32.min(inner[2] - radius[0] - radius[1])),
        -(0f32.min(inner[3] - radius[1] - radius[2])),
        -(0f32.min(inner[2] - radius[3] - radius[2])),
    ];
    let (hb, vb) = (l + r, t + b);
    let ratio = [
        if hb > 0.0 { l / hb } else { 0.0 },
        if vb > 0.0 { t / vb } else { 0.0 },
        if hb > 0.0 { r / hb } else { 0.0 },
        if vb > 0.0 { b / vb } else { 0.0 },
    ];
    let red = [
        [over[1] * ratio[0], over[0] * ratio[1]],
        [over[1] * ratio[2], over[2] * ratio[1]],
        [over[3] * ratio[2], over[2] * ratio[3]],
        [over[3] * ratio[0], over[0] * ratio[3]],
    ];
    // What a corner cannot shrink.
    let left: [V2; 4] = std::array::from_fn(|i| red[i].map(|v| (v - radius[i]).max(0.0)));
    let dist: [V2; 4] = std::array::from_fn(|i| {
        let (p, n) = (left[(i + 3) % 4], left[(i + 1) % 4]);
        [0, 1].map(|k| (radius[i] - red[i][k] - p[k] - n[k]).max(0.0))
    });
    std::array::from_fn(|i| {
        let (p, n) = (left[(i + 3) % 4], left[(i + 1) % 4]);
        [0, 1].map(|k| {
            let stuck = (n[k] + p[k] - dist[i][k]).max(0.0);
            dist[i][k] / (radius[i] - stuck).max(f32::EPSILON)
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn rounded_rectangle(
    name: &'static str,
    style: Rect,
    radius: [f32; 4],
    ring: Rect,
    inner: Rect,
    detail: i32,
    skew: V2,
    filled: bool,
) -> Ring {
    let detail = if radius.iter().any(|&r| r > 0.0) {
        detail
    } else {
        1
    };
    let ring_r = inner_radius(style, ring, radius);
    let ring_s = corner_scale(style, ring, ring_r);
    let inner_r = inner_radius(style, inner, radius);
    let inner_s = corner_scale(style, inner, inner_r);
    let centres = |c: Rect, r: [f32; 4], s: [V2; 4]| -> [V2; 4] {
        [
            [c[0] + r[0] * s[0][0], c[1] + r[0] * s[0][1]],
            [c[0] + c[2] - r[1] * s[1][0], c[1] + r[1] * s[1][1]],
            [c[0] + c[2] - r[2] * s[2][0], c[1] + c[3] - r[2] * s[2][1]],
            [c[0] + r[3] * s[3][0], c[1] + c[3] - r[3] * s[3][1]],
        ]
    };
    let (outer_c, inner_c) = (
        centres(ring, ring_r, ring_s),
        centres(inner, inner_r, inner_s),
    );
    let mid = [style[0] + style[2] / 2.0, style[1] + style[3] / 2.0];
    let point = |c: V2, r: f32, s: V2, cos: f32, sin: f32| -> V2 {
        let (x, y) = (r * cos * s[0] + c[0], r * sin * s[1] + c[1]);
        [x - skew[0] * (y - mid[1]), y - skew[1] * (x - mid[0])]
    };
    let (mut inner_v, mut outer_v) = (vec![], vec![]);
    for k in 0..4 {
        for d in 0..=detail {
            let angle = (k as f64 + d as f64 / detail as f64) * std::f64::consts::FRAC_PI_2
                + std::f64::consts::PI;
            let (sin, cos) = (angle.sin() as f32, angle.cos() as f32);
            inner_v.push(point(inner_c[k], inner_r[k], inner_s[k], cos, sin));
            if !filled {
                outer_v.push(point(outer_c[k], ring_r[k], ring_s[k], cos, sin));
            }
        }
    }
    Ring {
        name,
        inner: inner_v,
        outer: outer_v,
    }
}

fn adapt(a: usize, b: usize, out: &mut [f32; 4], v: &[f32; 4], total: f32, max_a: f32, max_b: f32) {
    let factor = (total / (v[a] + v[b])).min(1.0);
    out[a] = (v[a] * factor).min(max_a).min(out[a]);
    out[b] = (v[b] * factor).min(max_b).min(out[b]);
}

/// The rings Godot's `StyleBoxFlat::draw` appends for `b` over `rect` with the smoothed edge
/// `aa` units wide, in drawing order.
pub fn draw(b: &UiStyleBoxFlat, rect: Rect, aa: f32) -> Vec<Ring> {
    let bw = b.border_widths.map(|w| w as f32);
    let radius = b.corner_radii.map(|r| r as f32);
    let draw_border = bw.iter().any(|&w| w > 0.0);
    let draw_shadow = b.shadow_size > 0;
    let mut out = vec![];
    if !draw_border && !b.draw_center && !draw_shadow {
        return out;
    }
    let e = b.expand_margins;
    let style = grow(rect, e[0], e[1], e[2], e[3]);
    let rounded = radius.iter().any(|&r| r > 0.0);
    let aa_on = (rounded || b.skew.iter().any(|s| s.abs() > 1e-5)) && b.anti_aliasing;
    let blend_on = b.border_blend && draw_border;
    let (w, h) = (style[2].max(0.0), style[3].max(0.0));
    let mut ab = [1e6; 4];
    adapt(1, 3, &mut ab, &bw, h, h, h);
    adapt(0, 2, &mut ab, &bw, w, w, w);
    let mut ar = [1e6; 4];
    adapt(1, 2, &mut ar, &radius, h, h - ab[3], h - ab[1]);
    adapt(0, 3, &mut ar, &radius, h, h - ab[3], h - ab[1]);
    adapt(0, 1, &mut ar, &radius, w, w - ab[2], w - ab[0]);
    adapt(3, 2, &mut ar, &radius, w, w - ab[2], w - ab[0]);
    let infill = grow(style, -ab[0], -ab[1], -ab[2], -ab[3]);
    let mut bsr = style;
    if aa_on {
        for (i, &width) in bw.iter().enumerate() {
            if width > 0.0 {
                let mut g = [0.0; 4];
                g[i] = -aa;
                bsr = grow(bsr, g[0], g[1], g[2], g[3]);
            }
        }
    }
    let (d, skew) = (b.corner_detail.clamp(1, 20), b.skew);
    if draw_shadow {
        let s = b.shadow_size as f32;
        let o = b.shadow_offset;
        let inner = [style[0] + o[0], style[1] + o[1], style[2], style[3]];
        let ring = grow(inner, s, s, s, s);
        out.push(rounded_rectangle(
            "shadow", inner, ar, ring, inner, d, skew, false,
        ));
        if b.draw_center {
            out.push(rounded_rectangle(
                "shadow_fill",
                inner,
                ar,
                inner,
                inner,
                d,
                skew,
                true,
            ));
        }
    }
    if draw_border && !aa_on {
        out.push(rounded_rectangle(
            "border", bsr, ar, bsr, infill, d, skew, false,
        ));
    }
    if b.draw_center && (!aa_on || blend_on) {
        out.push(rounded_rectangle(
            "fill", bsr, ar, infill, infill, d, skew, true,
        ));
    }
    if aa_on {
        let mut bwid = [0.0; 4];
        let mut fwid = [0.0; 4];
        for i in 0..4 {
            if draw_border && bw[i] > 0.0 {
                bwid[i] = aa;
            } else {
                fwid[i] = aa;
            }
        }
        let half = |v: [f32; 4]| v.map(|x| x * 0.5);
        if b.draw_center {
            let fh = half(fwid);
            let fill_tr = grow(infill, fh[0], fh[1], fh[2], fh[3]);
            let fill_col = grow(fill_tr, -fwid[0], -fwid[1], -fwid[2], -fwid[3]);
            if !blend_on {
                out.push(rounded_rectangle(
                    "fill_core",
                    bsr,
                    ar,
                    fill_col,
                    fill_col,
                    d,
                    skew,
                    true,
                ));
            }
            if !blend_on || !draw_border {
                out.push(rounded_rectangle(
                    "fill_edge",
                    bsr,
                    ar,
                    fill_tr,
                    fill_col,
                    d,
                    skew,
                    false,
                ));
            }
        }
        if draw_border {
            let bh = half(bwid);
            let in_col = grow(infill, bh[0], bh[1], bh[2], bh[3]);
            let in_tr = grow(in_col, -bwid[0], -bwid[1], -bwid[2], -bwid[3]);
            let out_tr = grow(style, bh[0], bh[1], bh[2], bh[3]);
            let out_col = grow(bsr, bh[0], bh[1], bh[2], bh[3]);
            let inner = if blend_on { infill } else { in_col };
            out.push(rounded_rectangle(
                "border_ring",
                bsr,
                ar,
                out_col,
                inner,
                d,
                skew,
                false,
            ));
            if !blend_on {
                out.push(rounded_rectangle(
                    "border_inner_edge",
                    bsr,
                    ar,
                    in_col,
                    in_tr,
                    d,
                    skew,
                    false,
                ));
            }
            out.push(rounded_rectangle(
                "border_outer_edge",
                bsr,
                ar,
                out_tr,
                out_col,
                d,
                skew,
                false,
            ));
        }
    }
    out
}

/// Points along a ring's middle line with the unit direction from its inner to its outer side:
/// each vertex pair and each chord between pairs. Pairs closer than `min_width` are left out.
pub fn middle(ring: &Ring, min_width: f32) -> Vec<(V2, V2)> {
    let n = ring.inner.len();
    let pair = |i: usize| {
        let (a, b) = (ring.inner[i % n], ring.outer[i % n]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = d[0].hypot(d[1]);
        ([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], d, len)
    };
    let mut out = vec![];
    for i in 0..n {
        let (p, d, len) = pair(i);
        let (q, e, len2) = pair(i + 1);
        if len < min_width {
            continue;
        }
        out.push((p, d.map(|v| v / len)));
        if len2 >= min_width && (q[0] - p[0]).hypot(q[1] - p[1]) > 1e-3 {
            let s = [d[0] / len + e[0] / len2, d[1] / len + e[1] / len2];
            let l = s[0].hypot(s[1]);
            out.push(([(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0], s.map(|v| v / l)));
        }
    }
    out
}
