//! Submerged volume of a shape below a fluid surface (plane clipping of polyhedra), the input of
//! buoyancy.

use super::CompoundShape;
use crate::debug::{CastShadow, Color, StepDrawSettings, query_draw, query_draws};
use crate::geometry::{AABox, Plane};
use crate::math::{Affine3A, Vec3A, to_rvec3};

pub(crate) fn draws(s: &StepDrawSettings) -> bool {
    s.submerged_volumes
}

/// The center of buoyancy of a shape as a small red sphere, while buoyancy is drawn.
pub(crate) fn draw_center_of_buoyancy(center: Vec3A) {
    query_draw(draws, |r, base| {
        r.draw_wire_sphere(base + to_rvec3(center), 0.05, Color::RED, 1);
    });
}

/// Part of the surface inside a polyhedron (green, with white edges), while buoyancy is drawn.
fn draw_cut(draw: bool, triangles: &[[Vec3A; 3]]) {
    if !draw {
        return;
    }
    query_draw(draws, |r, base| {
        for t in triangles {
            let [a, b, c] = t.map(|p| base + to_rvec3(p));
            r.draw_triangle(a, b, c, Color::GREEN, CastShadow::Off);
            r.draw_wire_triangle(a, b, c, Color::WHITE);
        }
    });
}

/// How much of a shape lies below a fluid surface.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SubmergedVolume {
    /// Volume of the whole (scaled) shape.
    pub total_volume: f32,
    /// Volume below the surface.
    pub submerged_volume: f32,
    /// Center of the submerged volume, in the space of the transform passed in (zero when
    /// nothing is submerged).
    pub center_of_buoyancy: Vec3A,
}

/// A polyhedron vertex with its signed distance to the surface (positive is above).
#[derive(Clone, Copy, Debug, Default)]
pub struct SubmergedPoint {
    pub position: Vec3A,
    pub distance_to_surface: f32,
    pub above_surface: bool,
}

/// Intersects a closed polyhedron with a fluid surface. Construct it with the vertices, add every
/// face (counter clockwise seen from outside) that does not use the reference point, then read
/// the result. Each face forms a tetrahedron with the lowest vertex, which is clipped by the
/// surface.
pub struct PolyhedronSubmergedVolumeCalculator<'a> {
    points: &'a [SubmergedPoint],
    all_below: bool,
    all_above: bool,
    reference_point: usize,
    submerged_volume: f32,
    center_of_buoyancy: Vec3A,
    /// Whether the cut through the surface is drawn.
    draw: bool,
}

/// Volume times 6 and center times 4 of a fully submerged tetrahedron.
fn tetrahedron_volume4(v1: Vec3A, v2: Vec3A, v3: Vec3A, v4: Vec3A) -> (f32, Vec3A) {
    // The reference point lies on the hull, so every contribution is positive.
    let volume = (v1 - v4).dot((v2 - v4).cross(v3 - v4)).max(0.0);
    (volume, v1 + v2 + v3 + v4)
}

/// Point where the edge from `v1` (distance `d1`) to `v2` (distance `d2`) crosses the surface.
fn plane_intersection(v1: Vec3A, d1: f32, v2: Vec3A, d2: f32) -> Vec3A {
    let delta = d1 - d2;
    if delta.abs() < 1.0e-6 {
        v1 // parallel to the surface, any point will do
    } else {
        v1 + d1 * (v2 - v1) / delta
    }
}

/// Only `p1` is submerged: the cut is a smaller tetrahedron.
fn tetrahedron_volume1(
    p1: &SubmergedPoint,
    p2: &SubmergedPoint,
    p3: &SubmergedPoint,
    p4: &SubmergedPoint,
    draw: bool,
) -> (f32, Vec3A) {
    let (v1, d1) = (p1.position, p1.distance_to_surface);
    let v2 = plane_intersection(v1, d1, p2.position, p2.distance_to_surface);
    let v3 = plane_intersection(v1, d1, p3.position, p3.distance_to_surface);
    let v4 = plane_intersection(v1, d1, p4.position, p4.distance_to_surface);
    draw_cut(draw, &[[v4, v3, v2]]);
    tetrahedron_volume4(v1, v2, v3, v4)
}

/// `p1` and `p2` are submerged: the cut is a wedge, summed as three tetrahedra around a point on
/// the cut.
fn tetrahedron_volume2(
    p1: &SubmergedPoint,
    p2: &SubmergedPoint,
    p3: &SubmergedPoint,
    p4: &SubmergedPoint,
    draw: bool,
) -> (f32, Vec3A) {
    let (v1, d1) = (p1.position, p1.distance_to_surface);
    let (v2, d2) = (p2.position, p2.distance_to_surface);
    let (v3, d3) = (p3.position, p3.distance_to_surface);
    let (v4, d4) = (p4.position, p4.distance_to_surface);
    let c = plane_intersection(v1, d1, v3, d3);
    let d = plane_intersection(v1, d1, v4, d4);
    let e = plane_intersection(v2, d2, v4, d4);
    let f = plane_intersection(v2, d2, v3, d3);
    draw_cut(draw, &[[c, e, d], [c, f, e]]);
    let (vol1, c1) = tetrahedron_volume4(e, f, v2, c);
    let (vol2, c2) = tetrahedron_volume4(e, v1, d, c);
    let (vol3, c3) = tetrahedron_volume4(e, v2, v1, c);
    let volume = vol1 + vol2 + vol3;
    let center = if volume > 0.0 {
        (vol1 * c1 + vol2 * c2 + vol3 * c3) / volume
    } else {
        Vec3A::ZERO
    };
    (volume, center)
}

/// `p1`, `p2` and `p3` are submerged: the whole tetrahedron minus the dry tip.
fn tetrahedron_volume3(
    p1: &SubmergedPoint,
    p2: &SubmergedPoint,
    p3: &SubmergedPoint,
    p4: &SubmergedPoint,
    draw: bool,
) -> (f32, Vec3A) {
    let (v4, d4) = (p4.position, p4.distance_to_surface);
    let v1 = plane_intersection(p1.position, p1.distance_to_surface, v4, d4);
    let v2 = plane_intersection(p2.position, p2.distance_to_surface, v4, d4);
    let v3 = plane_intersection(p3.position, p3.distance_to_surface, v4, d4);
    draw_cut(draw, &[[v3, v2, v1]]);
    let (dry_volume, dry_center) = tetrahedron_volume4(v1, v2, v3, v4);
    let (total_volume, total_center) =
        tetrahedron_volume4(p1.position, p2.position, p3.position, v4);
    let volume = (total_volume - dry_volume).max(0.0);
    let center = if volume > 0.0 {
        (total_center * total_volume - dry_center * dry_volume) / volume
    } else {
        Vec3A::ZERO
    };
    (volume, center)
}

impl<'a> PolyhedronSubmergedVolumeCalculator<'a> {
    /// Transforms `points` by `transform` into `buffer` (which needs room for all of them) and
    /// measures them against `surface` (normal pointing up, out of the fluid).
    pub fn new(
        transform: &Affine3A,
        points: impl IntoIterator<Item = Vec3A>,
        surface: &Plane,
        buffer: &'a mut [SubmergedPoint],
    ) -> Self {
        let (mut all_above, mut all_below) = (true, true);
        let (mut reference_point, mut reference_distance) = (0, f32::MAX);
        let mut n = 0;
        for (slot, p) in buffer.iter_mut().zip(points) {
            let position = transform.transform_point3a(p);
            let distance = surface.signed_distance(position);
            let above = distance >= 0.0;
            all_above &= above;
            all_below &= !above;
            if reference_distance > distance {
                reference_point = n;
                reference_distance = distance;
            }
            *slot = SubmergedPoint {
                position,
                distance_to_surface: distance,
                above_surface: above,
            };
            n += 1;
        }
        Self {
            points: &buffer[..n],
            all_below,
            all_above,
            reference_point,
            submerged_volume: 0.0,
            center_of_buoyancy: Vec3A::ZERO,
            draw: query_draws(draws),
        }
    }

    pub fn are_all_above(&self) -> bool {
        self.all_above
    }

    pub fn are_all_below(&self) -> bool {
        self.all_below
    }

    /// The lowest point; faces using it add nothing and must be skipped.
    pub fn reference_point_index(&self) -> usize {
        self.reference_point
    }

    /// Adds a triangle of the polyhedron (counter clockwise seen from outside).
    pub fn add_face(&mut self, i1: usize, i2: usize, i3: usize) {
        debug_assert!(
            i1 != self.reference_point && i2 != self.reference_point && i3 != self.reference_point,
            "a face using the reference point adds no volume"
        );
        let r = &self.points[self.reference_point];
        let (p1, p2, p3) = (&self.points[i1], &self.points[i2], &self.points[i3]);
        let code = (!p1.above_surface as u32)
            | ((!p2.above_surface as u32) << 1)
            | ((!p3.above_surface as u32) << 2);
        let draw = self.draw;
        let (volume, center) = match code {
            0b000 => tetrahedron_volume1(r, p3, p2, p1, draw),
            0b001 => tetrahedron_volume2(r, p1, p3, p2, draw),
            0b010 => tetrahedron_volume2(r, p2, p1, p3, draw),
            0b100 => tetrahedron_volume2(r, p3, p2, p1, draw),
            0b011 => tetrahedron_volume3(r, p2, p1, p3, draw),
            0b101 => tetrahedron_volume3(r, p1, p3, p2, draw),
            0b110 => tetrahedron_volume3(r, p3, p2, p1, draw),
            _ => tetrahedron_volume4(r.position, p3.position, p2.position, p1.position),
        };
        self.submerged_volume += volume;
        self.center_of_buoyancy += volume * center;
    }

    /// Submerged volume and its center (zero when nothing is submerged).
    pub fn result(&self) -> (f32, Vec3A) {
        // The sums are 6 x volume and 4 x center, weighted by 6 x volume.
        let center = if self.submerged_volume > 0.0 {
            self.center_of_buoyancy / (4.0 * self.submerged_volume)
        } else {
            Vec3A::ZERO
        };
        (self.submerged_volume / 6.0, center)
    }
}

/// The submerged volume of a convex shape approximated by its local bounding box (scaled), which
/// is exact for boxes. The box is centered on the center of mass.
pub(crate) fn bounding_box_submerged_volume(
    local_bounds: &AABox,
    com_transform: &Affine3A,
    scale: Vec3A,
    surface: &Plane,
) -> SubmergedVolume {
    let extent = local_bounds.extent() * scale.abs();
    let total_volume = 8.0 * extent.x * extent.y * extent.z;

    const POINTS: [Vec3A; 8] = [
        Vec3A::new(-1.0, -1.0, -1.0),
        Vec3A::new(1.0, -1.0, -1.0),
        Vec3A::new(-1.0, 1.0, -1.0),
        Vec3A::new(1.0, 1.0, -1.0),
        Vec3A::new(-1.0, -1.0, 1.0),
        Vec3A::new(1.0, -1.0, 1.0),
        Vec3A::new(-1.0, 1.0, 1.0),
        Vec3A::new(1.0, 1.0, 1.0),
    ];
    const FACES: [[usize; 4]; 6] = [
        [0, 2, 3, 1],
        [4, 6, 2, 0],
        [4, 5, 7, 6],
        [1, 3, 7, 5],
        [2, 6, 7, 3],
        [0, 1, 5, 4],
    ];

    let mut buffer = [SubmergedPoint::default(); 8];
    let transform = *com_transform * Affine3A::from_scale(extent.into());
    let mut calc =
        PolyhedronSubmergedVolumeCalculator::new(&transform, POINTS, surface, &mut buffer);
    let (submerged_volume, center_of_buoyancy) = if calc.are_all_above() {
        (0.0, Vec3A::ZERO)
    } else if calc.are_all_below() {
        (total_volume, com_transform.translation)
    } else {
        let reference = calc.reference_point_index();
        for f in FACES.iter().filter(|f| !f.contains(&reference)) {
            calc.add_face(f[0], f[1], f[2]);
            calc.add_face(f[0], f[2], f[3]);
        }
        calc.result()
    };
    draw_center_of_buoyancy(center_of_buoyancy);
    SubmergedVolume {
        total_volume,
        submerged_volume,
        center_of_buoyancy,
    }
}

/// Sums the children of a compound; the center is weighted by the submerged volumes.
pub(crate) fn compound_submerged_volume(
    compound: &dyn CompoundShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    surface: &Plane,
) -> SubmergedVolume {
    let mut out = SubmergedVolume::default();
    for sub in compound.sub_shapes() {
        let transform = *com_transform * sub.local_transform_no_scale(scale);
        let child = sub
            .shape
            .submerged_volume(&transform, sub.transform_scale(scale), surface);
        out.total_volume += child.total_volume;
        out.submerged_volume += child.submerged_volume;
        out.center_of_buoyancy += child.submerged_volume * child.center_of_buoyancy;
    }
    if out.submerged_volume > 0.0 {
        out.center_of_buoyancy /= out.submerged_volume;
    }
    draw_center_of_buoyancy(out.center_of_buoyancy);
    out
}

#[cfg(test)]
mod tests;
