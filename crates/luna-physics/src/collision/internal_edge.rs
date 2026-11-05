//! Removal of hits against internal edges ("ghost collisions") of triangle soups.
//!
//! Face contacts are accepted right away and "void" the vertices of their face. The remaining
//! (edge and vertex) contacts are handled deepest first: one whose closest feature consists only
//! of voided vertices touches an edge shared with a face we already collide with, and is dropped.

use crate::collision::{
    ActiveEdgeMode, CollectFacesMode, CollideShapeCollector, CollideShapeResult,
    CollideShapeSettings, CollisionCollector, ShapeFilter, collide_shape_vs_shape,
};
use crate::debug::{Color, DebugRenderer, query_draw, query_draws};
use crate::math::{Affine3A, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::shape::{Shape, SubShapeId, SubShapeIdCreator};

/// cos(1 degree): a contact normal this close to the face normal is a face contact.
const FACE_CONTACT_COS: f32 = 0.999848;

/// Passes on the hits of a convex shape (shape 1) against triangles (shape 2) that do not hit
/// internal edges. Needs `ActiveEdgeMode::CollideWithAll` and `CollectFacesMode::CollectFaces`;
/// call [`flush`](Self::flush) after the query (`on_body_end` does so too).
pub struct InternalEdgeRemovingCollector<'a, 'c> {
    chained: &'a mut CollideShapeCollector<'c>,
    /// Vertices of shape 2 already in contact, per sub shape of shape 1 (a compound shape 1 is
    /// not one convex shape).
    voided: Vec<(Vec3A, SubShapeId)>,
    delayed: Vec<CollideShapeResult>,
    vertex_tolerance_sq: f32,
    early_out: f32,
    /// Whether the step draws what this collector decides.
    draw: bool,
}

fn draws(s: &crate::debug::StepDrawSettings) -> bool {
    s.internal_edge_removal
}

/// A hit's face (a polygon) and its penetration axis as an arrow from the contact point.
fn draw_hit(r: &mut dyn DebugRenderer, base: RVec3, hit: &CollideShapeResult, color: Color) {
    let m = Affine3A::from_translation(to_vec3a(base).into());
    r.draw_wire_polygon(&m, &hit.shape2_face, color, 0.0);
    let from = base + to_rvec3(hit.contact_point_on2);
    let axis = hit.penetration_axis.normalize_or_zero();
    r.draw_arrow(from, from + to_rvec3(axis), color, 0.1);
}

impl<'a, 'c> InternalEdgeRemovingCollector<'a, 'c> {
    pub fn new(chained: &'a mut CollideShapeCollector<'c>, vertex_tolerance_sq: f32) -> Self {
        let early_out = chained.early_out_fraction();
        Self {
            chained,
            voided: Vec::new(),
            delayed: Vec::new(),
            vertex_tolerance_sq,
            early_out,
            draw: query_draws(draws),
        }
    }

    fn is_voided(&self, id: SubShapeId, v: Vec3A) -> bool {
        self.voided
            .iter()
            .any(|&(f, s)| s == id && (v - f).length_squared() <= self.vertex_tolerance_sq)
    }

    fn void_features(&mut self, r: &CollideShapeResult) {
        for &v in r.shape2_face.iter() {
            if !self.is_voided(r.sub_shape_id1, v) {
                self.voided.push((v, r.sub_shape_id1));
            }
        }
    }

    fn chain(&mut self, r: &CollideShapeResult) {
        self.chained.add_hit(r);
        let fraction = self.chained.early_out_fraction();
        self.update_early_out_fraction(fraction);
    }

    fn chain_and_void(&mut self, r: &CollideShapeResult) {
        self.chain(r);
        self.void_features(r);
        if self.draw {
            query_draw(draws, |d, base| draw_hit(d, base, r, Color::GREEN));
        }
    }

    /// Decides on the hits that were not face contacts.
    pub fn flush(&mut self) {
        let mut delayed = std::mem::take(&mut self.delayed);
        // Deepest first; stable, so equal depths keep the order they were found in.
        delayed.sort_by(|a, b| b.penetration_depth.total_cmp(&a.penetration_depth));
        for (i, r) in delayed.iter().enumerate() {
            let (v1, v2) = closest_feature(r);
            let face = &r.shape2_face;
            let voided = self.is_voided(r.sub_shape_id1, face[v1])
                && (v1 == v2 || self.is_voided(r.sub_shape_id1, face[v2]));
            if self.draw {
                let color_of = |voided| if voided { Color::RED } else { Color::YELLOW };
                let ends =
                    [v1, v2].map(|v| (face[v], color_of(self.is_voided(r.sub_shape_id1, face[v]))));
                query_draw(draws, |d, base| {
                    let at = base + to_rvec3(r.contact_point_on2);
                    let text = format!("{i}: {}", r.penetration_depth);
                    d.draw_text_3d(at, &text, color_of(voided), 0.1);
                    draw_hit(d, base, r, color_of(voided));
                    for (v, color) in ends {
                        d.draw_marker(base + to_rvec3(v), color, 0.1);
                    }
                });
            }
            if !voided {
                self.chain(r);
            }
            self.void_features(r);
        }
        delayed.clear();
        self.delayed = delayed;
        self.voided.clear();
    }
}

/// Indices of the vertex (twice) or edge of shape 2's face closest to the contact point.
fn closest_feature(r: &CollideShapeResult) -> (usize, usize) {
    let face = &r.shape2_face;
    let n = face.len();
    let (mut best_dist_sq, mut best) = (f32::MAX, (0, 0));
    let mut v1_index = n - 1;
    let mut v1 = face[v1_index] - r.contact_point_on2;
    for v2_index in 0..n {
        let v2 = face[v2_index] - r.contact_point_on2;
        let v1_v2 = v2 - v1;
        let denominator = v1_v2.length_squared();
        // Closest point on the segment; when it is v2, the next iteration tests it.
        let candidate = if denominator < f32::EPSILON * f32::EPSILON {
            Some((v1, (v1_index, v1_index)))
        } else {
            let fraction = -v1.dot(v1_v2) / denominator;
            if fraction < 1.0e-6 {
                Some((v1, (v1_index, v1_index)))
            } else if fraction < 1.0 - 1.0e-6 {
                Some((v1 + fraction * v1_v2, (v1_index, v2_index)))
            } else {
                None
            }
        };
        if let Some((closest, feature)) = candidate {
            let dist_sq = closest.length_squared();
            if dist_sq < best_dist_sq {
                best_dist_sq = dist_sq;
                best = feature;
            }
        }
        v1_index = v2_index;
        v1 = v2;
    }
    best
}

impl CollisionCollector<CollideShapeResult> for InternalEdgeRemovingCollector<'_, '_> {
    fn add_hit(&mut self, r: &CollideShapeResult) {
        // Needs a face with a normal.
        let face = &r.shape2_face;
        if face.len() < 3 {
            return self.chain_and_void(r);
        }
        let triangle_normal = (face[1] - face[0]).cross(face[2] - face[0]);
        let triangle_normal_len = triangle_normal.length();
        if triangle_normal_len < 1.0e-6 {
            return self.chain_and_void(r);
        }
        let contact_normal = -r.penetration_axis;
        let contact_normal_len = r.penetration_axis.length();
        if triangle_normal.dot(contact_normal)
            > FACE_CONTACT_COS * contact_normal_len * triangle_normal_len
        {
            return self.chain_and_void(r);
        }
        self.delayed.push(*r);
    }

    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }

    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }

    fn on_body(&mut self, body: crate::body::BodyId) {
        self.chained.on_body(body);
    }

    fn on_body_end(&mut self) {
        self.flush();
        self.chained.on_body_end();
    }
}

/// [`collide_shape_vs_shape`] without the hits against internal edges of shape 2.
#[allow(clippy::too_many_arguments)]
pub fn collide_shape_vs_shape_with_internal_edge_removal(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    center_of_mass_transform1: &Affine3A,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    debug_assert_eq!(settings.active_edge_mode, ActiveEdgeMode::CollideWithAll);
    debug_assert_eq!(settings.collect_faces_mode, CollectFacesMode::CollectFaces);
    let mut wrapper = InternalEdgeRemovingCollector::new(
        collector,
        settings.internal_edge_removal_vertex_tolerance_sq,
    );
    collide_shape_vs_shape(
        shape1,
        shape2,
        scale1,
        scale2,
        center_of_mass_transform1,
        center_of_mass_transform2,
        sub_shape_id_creator1,
        sub_shape_id_creator2,
        settings,
        &mut wrapper,
        filter,
    );
    wrapper.flush();
}
