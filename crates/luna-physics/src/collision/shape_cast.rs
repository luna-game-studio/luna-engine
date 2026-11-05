//! Sweeping a shape through space: the cast, its settings and results.

use crate::body::BodyId;
use crate::collision::{
    ActiveEdgeMode, BackFaceMode, CollectFacesMode, CollisionCollector, CollisionResult,
};
use crate::geometry::AABox;
use crate::math::{Affine3A, Vec3A};
use crate::settings::{DEFAULT_COLLISION_TOLERANCE, DEFAULT_PENETRATION_TOLERANCE};
use crate::shape::{Shape, SubShapeId, SupportingFace};

/// A shape moving from `center_of_mass_start` along `direction`.
#[derive(Clone, Copy, Debug)]
pub struct ShapeCast<'a> {
    /// The moving shape (meshes and height fields cannot be cast).
    pub shape: &'a dyn Shape,
    /// Local scale of the moving shape (around its center of mass).
    pub scale: Vec3A,
    /// Start position and orientation of the center of mass.
    pub center_of_mass_start: Affine3A,
    /// Direction and length of the sweep; hits beyond it are not reported.
    pub direction: Vec3A,
    /// World bounds of the shape at the start.
    pub shape_world_bounds: AABox,
}

impl<'a> ShapeCast<'a> {
    pub fn new(
        shape: &'a dyn Shape,
        scale: Vec3A,
        center_of_mass_start: Affine3A,
        direction: Vec3A,
    ) -> Self {
        Self {
            shape,
            scale,
            center_of_mass_start,
            direction,
            shape_world_bounds: shape.world_space_bounds(&center_of_mass_start, scale),
        }
    }

    /// A cast of a shape placed by its world transform (rather than its center of mass transform).
    pub fn from_world_transform(
        shape: &'a dyn Shape,
        scale: Vec3A,
        world_transform: &Affine3A,
        direction: Vec3A,
    ) -> Self {
        let mut com = *world_transform;
        com.translation = world_transform.transform_point3a(shape.center_of_mass());
        Self::new(shape, scale, com, direction)
    }

    /// The cast transformed by `transform` (applied on the left).
    pub fn post_transformed(&self, transform: &Affine3A) -> Self {
        Self::new(
            self.shape,
            self.scale,
            *transform * self.center_of_mass_start,
            transform.transform_vector3a(self.direction),
        )
    }

    /// The cast moved by `translation`.
    pub fn post_translated(&self, translation: Vec3A) -> Self {
        let mut start = self.center_of_mass_start;
        start.translation += translation;
        Self::new(self.shape, self.scale, start, self.direction)
    }

    /// Center of mass position at `fraction` (0 = start, 1 = end).
    pub fn point_on_ray(&self, fraction: f32) -> Vec3A {
        self.center_of_mass_start.translation + fraction * self.direction
    }
}

/// Options for a shape cast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeCastSettings {
    pub active_edge_mode: ActiveEdgeMode,
    pub collect_faces_mode: CollectFacesMode,
    /// Objects closer than this are touching (m).
    pub collision_tolerance: f32,
    /// EPA stops when the squared distance changes less than this times depth^2.
    pub penetration_tolerance: f32,
    /// Movement hint for inactive edges (see `CollideShapeSettings`).
    pub active_edge_movement_direction: Vec3A,
    /// Inflates the cast shape by this radius in every direction (m).
    pub extra_convex_radius: f32,
    /// Report moving from the back to the front of triangles (meshes, height fields).
    pub back_face_mode_triangles: BackFaceMode,
    /// Report starting inside a convex shape and moving out of it.
    pub back_face_mode_convex: BackFaceMode,
    /// Cast the shrunk shape plus its convex radius: faster and better normals, rounder shape.
    pub use_shrunken_shape_and_convex_radius: bool,
    /// When the shapes overlap at the start, find the deepest penetration (costs extra time).
    pub return_deepest_point: bool,
}

impl Default for ShapeCastSettings {
    fn default() -> Self {
        Self {
            active_edge_mode: ActiveEdgeMode::CollideOnlyWithActive,
            collect_faces_mode: CollectFacesMode::NoFaces,
            collision_tolerance: DEFAULT_COLLISION_TOLERANCE,
            penetration_tolerance: DEFAULT_PENETRATION_TOLERANCE,
            active_edge_movement_direction: Vec3A::ZERO,
            extra_convex_radius: 0.0,
            back_face_mode_triangles: BackFaceMode::IgnoreBackFaces,
            back_face_mode_convex: BackFaceMode::IgnoreBackFaces,
            use_shrunken_shape_and_convex_radius: false,
            return_deepest_point: false,
        }
    }
}

impl ShapeCastSettings {
    /// Sets the back face mode for triangles and convex shapes.
    pub fn set_back_face_mode(&mut self, mode: BackFaceMode) {
        self.back_face_mode_triangles = mode;
        self.back_face_mode_convex = mode;
    }
}

/// A shape cast hit.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShapeCastResult {
    /// Contact point on the cast shape at the time of impact (world space).
    pub contact_point_on1: Vec3A,
    /// Contact point on the hit shape (world space).
    pub contact_point_on2: Vec3A,
    /// Contact normal from shape 1 to 2, or the penetration direction when they overlap at the start.
    pub penetration_axis: Vec3A,
    /// Distance between the contact points (penetration at fraction 0, else 0).
    pub penetration_depth: f32,
    pub sub_shape_id1: SubShapeId,
    pub sub_shape_id2: SubShapeId,
    /// Body that was hit (invalid for shape-level queries).
    pub body_id2: BodyId,
    pub shape1_face: SupportingFace,
    pub shape2_face: SupportingFace,
    /// Center of mass at impact = start + fraction * direction.
    pub fraction: f32,
    /// The cast hit a back face.
    pub is_back_face_hit: bool,
}

impl ShapeCastResult {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        fraction: f32,
        contact_point_on1: Vec3A,
        contact_point_on2: Vec3A,
        contact_normal_or_penetration_depth: Vec3A,
        is_back_face_hit: bool,
        sub_shape_id1: SubShapeId,
        sub_shape_id2: SubShapeId,
    ) -> Self {
        Self {
            contact_point_on1,
            contact_point_on2,
            penetration_axis: contact_normal_or_penetration_depth,
            penetration_depth: (contact_point_on2 - contact_point_on1).length(),
            sub_shape_id1,
            sub_shape_id2,
            fraction,
            is_back_face_hit,
            ..Default::default()
        }
    }

    /// The same hit seen from shape 2 moving in the opposite direction; `world_cast_direction`
    /// is the original cast direction in world space.
    pub fn reversed(&self, world_cast_direction: Vec3A) -> Self {
        let delta = self.fraction * world_cast_direction;
        let shift = |face: &SupportingFace| face.iter().map(|&v| v - delta).collect();
        Self {
            contact_point_on1: self.contact_point_on2 - delta,
            contact_point_on2: self.contact_point_on1 - delta,
            penetration_axis: -self.penetration_axis,
            penetration_depth: self.penetration_depth,
            sub_shape_id1: self.sub_shape_id2,
            sub_shape_id2: self.sub_shape_id1,
            body_id2: self.body_id2,
            shape1_face: shift(&self.shape2_face),
            shape2_face: shift(&self.shape1_face),
            fraction: self.fraction,
            is_back_face_hit: self.is_back_face_hit,
        }
    }
}

impl CollisionResult for ShapeCastResult {
    const INITIAL_EARLY_OUT_FRACTION: f32 = 1.0 + f32::EPSILON;
    const SHOULD_EARLY_OUT_FRACTION: f32 = -f32::MAX;
    /// Earlier hits are better; hits at fraction 0 are ordered by penetration (deepest first).
    fn early_out_fraction(&self) -> f32 {
        if self.fraction > 0.0 {
            self.fraction
        } else {
            -self.penetration_depth
        }
    }
}

/// Collector for shape casts.
pub type CastShapeCollector<'a> = dyn CollisionCollector<ShapeCastResult> + 'a;
