//! Shape vs shape collision: results and settings.

use crate::body::BodyId;
use crate::collision::{BackFaceMode, CollisionCollector, CollisionResult};
use crate::math::Vec3A;
use crate::settings::{
    DEFAULT_COLLISION_TOLERANCE, DEFAULT_INTERNAL_EDGE_REMOVAL_VERTEX_TOLERANCE_SQ,
    DEFAULT_PENETRATION_TOLERANCE,
};
use crate::shape::{SubShapeId, SupportingFace};

/// How edges of triangle based shapes that a moving object should not bump into are treated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveEdgeMode {
    /// Hits on inactive edges report the triangle normal instead of the edge normal.
    #[default]
    CollideOnlyWithActive,
    /// Every edge reports its own normal.
    CollideWithAll,
}

/// Whether colliding faces are reported along with the contact points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CollectFacesMode {
    CollectFaces,
    #[default]
    NoFaces,
}

/// Two colliding shapes.
#[derive(Clone, Copy, Debug, Default)]
pub struct CollideShapeResult {
    /// Contact point on the surface of shape 1 (world space).
    pub contact_point_on1: Vec3A,
    /// Contact point on the surface of shape 2 (world space); equals point 1 at zero penetration.
    pub contact_point_on2: Vec3A,
    /// Direction to move shape 2 out of collision (magnitude meaningless, world space).
    /// `-penetration_axis.normalize()` is the contact normal.
    pub penetration_axis: Vec3A,
    /// Distance to move shape 2 to resolve the collision; negative means separated by that much
    /// (only with a max separation distance, the points are then the closest points).
    pub penetration_depth: f32,
    pub sub_shape_id1: SubShapeId,
    pub sub_shape_id2: SubShapeId,
    /// Body of shape 2 (invalid for shape-level queries).
    pub body_id2: BodyId,
    /// Colliding face of shape 1 (only with `CollectFacesMode::CollectFaces`, world space).
    pub shape1_face: SupportingFace,
    /// Colliding face of shape 2 (only with `CollectFacesMode::CollectFaces`, world space).
    pub shape2_face: SupportingFace,
}

impl CollideShapeResult {
    pub fn new(
        contact_point_on1: Vec3A,
        contact_point_on2: Vec3A,
        penetration_axis: Vec3A,
        penetration_depth: f32,
        sub_shape_id1: SubShapeId,
        sub_shape_id2: SubShapeId,
    ) -> Self {
        Self {
            contact_point_on1,
            contact_point_on2,
            penetration_axis,
            penetration_depth,
            sub_shape_id1,
            sub_shape_id2,
            ..Default::default()
        }
    }

    /// The same hit seen from shape 2 (points, ids and faces swapped, axis negated).
    pub fn reversed(&self) -> Self {
        Self {
            contact_point_on1: self.contact_point_on2,
            contact_point_on2: self.contact_point_on1,
            penetration_axis: -self.penetration_axis,
            penetration_depth: self.penetration_depth,
            sub_shape_id1: self.sub_shape_id2,
            sub_shape_id2: self.sub_shape_id1,
            body_id2: self.body_id2,
            shape1_face: self.shape2_face,
            shape2_face: self.shape1_face,
        }
    }
}

impl CollisionResult for CollideShapeResult {
    const INITIAL_EARLY_OUT_FRACTION: f32 = f32::MAX;
    const SHOULD_EARLY_OUT_FRACTION: f32 = -f32::MAX;
    /// Deeper hits are better.
    fn early_out_fraction(&self) -> f32 {
        -self.penetration_depth
    }
}

/// Collector for shape vs shape collisions.
pub type CollideShapeCollector<'a> = dyn CollisionCollector<CollideShapeResult> + 'a;

/// Options for colliding two shapes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollideShapeSettings {
    pub active_edge_mode: ActiveEdgeMode,
    pub collect_faces_mode: CollectFacesMode,
    /// Objects closer than this are touching (GJK tolerance, m).
    pub collision_tolerance: f32,
    /// EPA stops when the squared distance changes less than this times depth^2.
    pub penetration_tolerance: f32,
    /// Movement hint for inactive edges: the triangle normal is only used when it hinders this
    /// movement less than the computed normal (zero disables the hint).
    pub active_edge_movement_direction: Vec3A,
    /// When > 0, nearby shapes up to this distance are reported with negative penetration depth.
    pub max_separation_distance: f32,
    /// How back facing triangles are treated.
    pub back_face_mode: BackFaceMode,
    /// Squared distance under which vertices count as shared by internal edge removal.
    pub internal_edge_removal_vertex_tolerance_sq: f32,
}

impl Default for CollideShapeSettings {
    fn default() -> Self {
        Self {
            active_edge_mode: ActiveEdgeMode::CollideOnlyWithActive,
            collect_faces_mode: CollectFacesMode::NoFaces,
            collision_tolerance: DEFAULT_COLLISION_TOLERANCE,
            penetration_tolerance: DEFAULT_PENETRATION_TOLERANCE,
            active_edge_movement_direction: Vec3A::ZERO,
            max_separation_distance: 0.0,
            back_face_mode: BackFaceMode::IgnoreBackFaces,
            internal_edge_removal_vertex_tolerance_sq:
                DEFAULT_INTERNAL_EDGE_REMOVAL_VERTEX_TOLERANCE_SQ,
        }
    }
}
