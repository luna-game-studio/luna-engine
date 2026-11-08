//! CPU tessellation into triangles: polylines (and arcs, which are polylines) with Godot's
//! feathered anti-aliasing, and polygons by ear clipping.

type V2 = [f32; 2];
type Color = [f32; 4];

/// Width of the transparent feather around anti-aliased lines (Godot's `FEATHER_SIZE`).
pub(crate) const FEATHER: f32 = 1.25;
const EPSILON: f32 = 1e-5;

/// One triangle: points and colours of its corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tri {
    pub p: [V2; 3],
    pub c: [Color; 3],
}

fn sub(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: V2, b: V2) -> V2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: V2, s: f32) -> V2 {
    [a[0] * s, a[1] * s]
}
fn dot(a: V2, b: V2) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: V2, b: V2) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: V2) -> f32 {
    dot(a, a).sqrt()
}
fn normalized(a: V2) -> V2 {
    let l = len(a);
    if l == 0.0 { [0.0; 2] } else { mul(a, 1.0 / l) }
}
/// Godot's `Vector2::orthogonal`.
fn orthogonal(a: V2) -> V2 {
    [a[1], -a[0]]
}
fn zero(a: V2) -> bool {
    a[0].abs() < EPSILON && a[1].abs() < EPSILON
}
fn approx(a: f32, b: f32) -> bool {
    a == b || (a - b).abs() < (EPSILON * a.abs()).max(EPSILON)
}
fn approx2(a: V2, b: V2) -> bool {
    approx(a[0], b[0]) && approx(a[1], b[1])
}

/// The width Godot draws an anti-aliased line with so that it and its feather look `width`
/// wide.
pub(crate) fn compensated(width: f32) -> f32 {
    if width <= 0.0 {
        width
    } else if width <= FEATHER * 2.0 + EPSILON {
        width * 0.5
    } else if width <= FEATHER * 4.0 + EPSILON {
        let t = (width - FEATHER * 2.0) / (FEATHER * 2.0);
        width * 0.5 + t * (width - FEATHER * 0.5 - width * 0.5)
    } else {
        width - FEATHER * 0.5
    }
}

fn segment_dir(points: &[V2], i: usize, prev: V2) -> V2 {
    if i == points.len() - 1 {
        return prev;
    }
    let d = normalized(sub(points[i + 1], points[i]));
    if zero(d) { prev } else { d }
}

fn edge_offset_clamped(seg: V2, prev: V2) -> V2 {
    let mut bisector = normalized(sub(mul(prev, len(seg)), mul(seg, len(prev))));
    let mut length = 1.0;
    let angle = cross(bisector, prev).atan2(dot(bisector, prev));
    let sin = angle.sin();
    if sin.abs() >= EPSILON && !approx2(seg, prev) {
        length = (1.0 / sin).clamp(-3.0, 3.0);
    } else {
        bisector = orthogonal(seg);
    }
    if zero(bisector) {
        bisector = orthogonal(seg);
    }
    mul(bisector, length)
}

/// Triangles of a triangle strip.
fn strip(points: &[V2], colors: &[Color], out: &mut Vec<Tri>) {
    for i in 2..points.len() {
        out.push(Tri {
            p: [points[i - 2], points[i - 1], points[i]],
            c: [colors[i - 2], colors[i - 1], colors[i]],
        });
    }
}

/// Godot's `canvas_item_add_polyline` for `width >= 0`: a strip along the points (mitred joins
/// with clamped miters; a polyline whose ends meet is closed) and, anti-aliased, two feather
/// strips fading to transparent. `colors` has one colour or one per point.
pub(crate) fn polyline(points: &[V2], colors: &[Color], width: f32, aa: bool) -> Vec<Tri> {
    let n = points.len();
    let mut out = vec![];
    if n < 2 {
        return out;
    }
    let width = if aa { compensated(width) } else { width };
    let closed = approx2(points[0], points[n - 1]);
    let mut first_dir = [0.0; 2];
    for i in 1..n {
        first_dir = normalized(sub(points[i], points[i - 1]));
        if !zero(first_dir) {
            break;
        }
    }
    let mut last_dir = [0.0; 2];
    for i in (1..n).rev() {
        last_dir = normalized(sub(points[i], points[i - 1]));
        if !zero(last_dir) {
            break;
        }
    }
    let ends = aa && !closed;
    let mut main = vec![[0.0; 2]; 2 * n + if ends { 4 } else { 0 }];
    let mut main_c = vec![[0.0; 4]; main.len()];
    let side = 2 * n + if closed { 0 } else { 5 };
    let (mut left, mut left_c) = (vec![[0.0; 2]; side], vec![[0.0; 4]; side]);
    let (mut right, mut right_c) = (vec![[0.0; 2]; side], vec![[0.0; 4]; side]);
    let border_size = if width < 1.0 {
        FEATHER * width
    } else {
        FEATHER
    };
    let (mut color, mut color2) = ([1.0; 4], [1.0, 1.0, 1.0, 0.0]);
    let mut prev_dir = [0.0; 2];
    for i in 0..n {
        let (first, last) = (i == 0, i == n - 1);
        let seg = segment_dir(points, i, prev_dir);
        if first && closed {
            prev_dir = last_dir;
        } else if last && closed {
            prev_dir = first_dir;
        }
        let base = if first && !closed {
            orthogonal(first_dir)
        } else if last && !closed {
            orthogonal(last_dir)
        } else {
            edge_offset_clamped(seg, prev_dir)
        };
        let edge = mul(base, width * 0.5);
        let border = mul(base, border_size);
        let pos = points[i];
        if let Some(&c) = colors.get(i) {
            color = c;
            color2 = [c[0], c[1], c[2], 0.0];
        }
        let j = if aa {
            2 * i + if closed { 0 } else { 2 }
        } else {
            2 * i
        };
        main[j] = add(pos, edge);
        main[j + 1] = sub(pos, edge);
        main_c[j] = color;
        main_c[j + 1] = color;
        if aa {
            left[j] = add(pos, edge);
            left[j + 1] = add(add(pos, edge), border);
            right[j] = sub(pos, edge);
            right[j + 1] = sub(sub(pos, edge), border);
            (left_c[j], left_c[j + 1]) = (color, color2);
            (right_c[j], right_c[j + 1]) = (color, color2);
            if first && !closed {
                let begin = mul(seg, -border_size);
                main[0] = add(add(pos, edge), begin);
                main[1] = add(sub(pos, edge), begin);
                (main_c[0], main_c[1]) = (color2, color2);
                left[0] = add(add(pos, edge), begin);
                left[1] = add(left[0], border);
                (left_c[0], left_c[1]) = (color2, color2);
                right[0] = add(sub(pos, edge), begin);
                right[1] = sub(right[0], border);
                (right_c[0], right_c[1]) = (color2, color2);
            }
            if last && !closed {
                let end = mul(prev_dir, border_size);
                let k = 2 * n + 2;
                main[k] = add(add(pos, edge), end);
                main[k + 1] = add(sub(pos, edge), end);
                (main_c[k], main_c[k + 1]) = (color2, color2);
                left[k] = add(pos, edge);
                left[k + 1] = add(add(add(pos, edge), end), border);
                left[k + 2] = add(add(pos, edge), end);
                (left_c[k], left_c[k + 1], left_c[k + 2]) = (color, color2, color2);
                right[k] = sub(pos, edge);
                right[k + 1] = sub(add(sub(pos, edge), end), border);
                right[k + 2] = add(sub(pos, edge), end);
                (right_c[k], right_c[k + 1], right_c[k + 2]) = (color, color2, color2);
            }
        }
        prev_dir = seg;
    }
    strip(&main, &main_c, &mut out);
    if aa {
        strip(&left, &left_c, &mut out);
        strip(&right, &right_c, &mut out);
    }
    out
}

/// `point_count` points of an arc from `start` to `end` (clamped to one turn), as Godot's
/// `draw_arc`.
pub(crate) fn arc(center: V2, radius: f32, start: f32, end: f32, point_count: u32) -> Vec<V2> {
    let tau = std::f32::consts::TAU;
    let delta = (end - start).clamp(-tau, tau);
    (0..point_count)
        .map(|i| {
            let t = i as f32 / (point_count as f32 - 1.0) * delta + start;
            [center[0] + radius * t.cos(), center[1] + radius * t.sin()]
        })
        .collect()
}

/// The segments (point pairs) of Godot's `draw_dashed_line`; `None` draws one plain line.
pub(crate) fn dashes(from: V2, to: V2, dash: f32, aligned: bool) -> Option<Vec<V2>> {
    let length = len(sub(to, from));
    let dir = normalized(sub(to, from));
    let step = mul(dir, dash);
    if length < dash || step == [0.0; 2] {
        return None;
    }
    let mut steps = if aligned {
        (length / dash).ceil()
    } else {
        (length / dash).floor()
    } as i32;
    if steps % 2 == 0 {
        steps -= 1;
    }
    let mut off = from;
    if aligned {
        off = add(off, mul(dir, (length - steps as f32 * dash) / 2.0));
    }
    let mut points = vec![[0.0; 2]; steps as usize + 1];
    let mut i = 0;
    while i < steps {
        points[i as usize] = if i == 0 { from } else { off };
        points[i as usize + 1] = if aligned && i == steps - 1 {
            to
        } else {
            add(off, step)
        };
        off = add(off, mul(step, 2.0));
        i += 2;
    }
    Some(points)
}

/// Triangle corner indices of a simple polygon by ear clipping; empty when it cannot be
/// triangulated (fewer than 3 points or self-intersecting).
pub(crate) fn triangulate(points: &[V2]) -> Vec<[usize; 3]> {
    let n = points.len();
    if n < 3 {
        return vec![];
    }
    let area: f32 = (0..n).map(|i| cross(points[i], points[(i + 1) % n])).sum();
    let mut v: Vec<usize> = if area > 0.0 {
        (0..n).collect()
    } else {
        (0..n).rev().collect()
    };
    let inside = |p: V2, a: V2, b: V2, c: V2| {
        cross(sub(b, a), sub(p, a)) >= 0.0
            && cross(sub(c, b), sub(p, b)) >= 0.0
            && cross(sub(a, c), sub(p, c)) >= 0.0
    };
    let mut out = vec![];
    let mut guard = 2 * v.len();
    let mut i = 0;
    while v.len() > 2 {
        if guard == 0 {
            return vec![];
        }
        guard -= 1;
        let m = v.len();
        let (a, b, c) = (v[i % m], v[(i + 1) % m], v[(i + 2) % m]);
        let (pa, pb, pc) = (points[a], points[b], points[c]);
        let convex = cross(sub(pb, pa), sub(pc, pa)) > EPSILON;
        let empty = v
            .iter()
            .all(|&k| k == a || k == b || k == c || !inside(points[k], pa, pb, pc));
        if convex && empty {
            out.push([a, b, c]);
            v.remove((i + 1) % m);
            guard = 2 * v.len();
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(t: &Tri) -> f32 {
        cross(sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0])).abs() / 2.0
    }

    #[test]
    fn a_straight_polyline_without_aa_covers_its_length_times_its_width() {
        let tris = polyline(
            &[[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]],
            &[[1.0; 4]],
            4.0,
            false,
        );
        assert_eq!(tris.len(), 4, "a strip of 6 points");
        let total: f32 = tris.iter().map(area).sum();
        assert!((total - 80.0).abs() < 1e-3, "{total}");
    }

    #[test]
    fn an_anti_aliased_polyline_adds_feather_strips_fading_to_transparent() {
        let tris = polyline(
            &[[0.0, 0.0], [10.0, 0.0]],
            &[[1.0, 0.0, 0.0, 1.0]],
            4.0,
            true,
        );
        // Main strip of 2 * 2 + 4 points, two feather strips of 2 * 2 + 5 points.
        assert_eq!(tris.len(), 6 + 7 + 7);
        let transparent = tris
            .iter()
            .flat_map(|t| t.c)
            .filter(|c| c[3] == 0.0)
            .count();
        assert!(transparent > 0);
        assert!(
            tris.iter()
                .flat_map(|t| t.c)
                .all(|c| c[..3] == [1.0, 0.0, 0.0])
        );
    }

    #[test]
    fn a_closed_square_polyline_mitres_its_corners() {
        let square = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
        ];
        let tris = polyline(&square, &[[1.0; 4]], 2.0, false);
        let total: f32 = tris.iter().map(area).sum();
        // A 12 x 12 square minus the 8 x 8 hole, the last strip quad closing onto the first.
        assert!((total - (144.0 - 64.0)).abs() < 1e-2, "{total}");
    }

    #[test]
    fn polygons_triangulate_into_n_minus_2_triangles_in_either_winding() {
        let l = [
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.0],
            [1.0, 1.0],
            [1.0, 3.0],
            [0.0, 3.0],
        ];
        assert_eq!(triangulate(&l).len(), 4);
        let mut r = l;
        r.reverse();
        let tris = triangulate(&r);
        assert_eq!(tris.len(), 4);
        let a: f32 = tris
            .iter()
            .map(|t| cross(sub(r[t[1]], r[t[0]]), sub(r[t[2]], r[t[0]])).abs() / 2.0)
            .sum();
        assert!(
            (a - 6.0).abs() < 1e-4,
            "the L covers 6 square units, got {a}"
        );
        assert!(triangulate(&l[..2]).is_empty());
    }

    #[test]
    fn dashes_alternate_with_gaps_and_aligned_dashes_end_on_both_ends() {
        let d = dashes([0.0, 0.0], [10.0, 0.0], 2.0, false).unwrap();
        let xs: Vec<f32> = d.iter().map(|p| p[0]).collect();
        assert_eq!(
            xs,
            [0.0, 2.0, 4.0, 6.0, 8.0, 10.0],
            "three dashes, two gaps"
        );
        let d = dashes([0.0, 0.0], [9.0, 0.0], 2.0, true).unwrap();
        assert_eq!((d[0], *d.last().unwrap()), ([0.0, 0.0], [9.0, 0.0]));
        assert!(dashes([0.0, 0.0], [1.0, 0.0], 2.0, false).is_none());
    }

    #[test]
    fn arcs_have_their_point_count_from_start_to_end() {
        let a = arc([0.0, 0.0], 2.0, 0.0, std::f32::consts::PI, 3);
        assert_eq!(a.len(), 3);
        assert!(approx2(a[1], [0.0, 2.0]) && approx2(a[2], [-2.0, 0.0]));
    }
}
