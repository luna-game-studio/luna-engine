//! The shape of a soft body: its faces as they were after the last update, so rays, shape
//! queries and swept rigid bodies hit soft bodies. Sub shape ids are face indices.

use std::any::Any;
use std::sync::Arc;

use super::{SoftBodyMotionProperties, SoftBodySharedSettings};
use crate::collision::{
    BackFaceMode, CastRayCollector, CastShapeCollector, CollidePointCollector,
    CollideShapeCollector, CollideShapeSettings, DispatchTable, RayCast, RayCastResult,
    RayCastSettings, ShapeCast, ShapeCastSettings, ShapeFilter, reversed_cast_shape,
    reversed_collide_shape,
};
use crate::geometry::{AABox, Plane};
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, Vec3A};
use crate::shape::triangle_queries::{self, TriangleVisitor, WalkTriangles};
use crate::shape::{
    MassProperties, Shape, ShapeRef, ShapeStats, ShapeSubType, ShapeType, SubShapeId,
    SubShapeIdCreator, SubmergedVolume, SupportingFace, TriangleSink,
};

/// A soft body's faces for queries. Every soft body carries one; it cannot be created by hand
/// or saved. It follows the vertices as of the last update (or state restore).
#[derive(Clone, Debug)]
pub struct SoftBodyShape {
    settings: Arc<SoftBodySharedSettings>,
    /// Vertex positions relative to the soft body's center of mass.
    positions: Vec<Vec3A>,
    local_bounds: AABox,
    faces_double_sided: bool,
}

impl SoftBodyShape {
    pub(crate) fn new(soft: &SoftBodyMotionProperties) -> Self {
        let mut shape = Self {
            settings: soft.settings().clone(),
            positions: Vec::new(),
            local_bounds: AABox::EMPTY,
            faces_double_sided: false,
        };
        shape.update(soft);
        shape
    }

    fn update(&mut self, soft: &SoftBodyMotionProperties) {
        self.positions.clear();
        self.positions
            .extend(soft.vertices().iter().map(|v| v.position));
        self.local_bounds = *soft.local_bounds();
        self.faces_double_sided = soft.faces_double_sided();
    }

    /// Bits of a sub shape id that hold the face index.
    pub fn sub_shape_id_bits(&self) -> u32 {
        match self.settings.faces.len() as u32 {
            0 => 0,
            n => 32 - (n - 1).leading_zeros(),
        }
    }

    /// The face a sub shape id names.
    pub fn face_index(&self, id: SubShapeId) -> u32 {
        id.pop_id(self.sub_shape_id_bits()).0
    }

    fn face_vertices(&self, face: u32) -> [Vec3A; 3] {
        self.settings.faces[face as usize]
            .vertex
            .map(|v| self.positions[v as usize])
    }

    fn with_back_faces(&self) -> bool {
        self.faces_double_sided
    }
}

/// Points the shape of a soft body at its vertices (reusing the shape when nothing else holds
/// it).
pub(crate) fn update_shape(shape: &mut ShapeRef, soft: &SoftBodyMotionProperties) {
    if let Some(s) =
        Arc::get_mut(shape).and_then(|s| (s as &mut dyn Any).downcast_mut::<SoftBodyShape>())
    {
        s.update(soft);
    } else {
        *shape = Arc::new(SoftBodyShape::new(soft));
    }
}

impl WalkTriangles for SoftBodyShape {
    fn walk_triangles<V: TriangleVisitor>(&self, id_creator: SubShapeIdCreator, visitor: &mut V) {
        let bits = self.sub_shape_id_bits();
        for i in 0..self.settings.faces.len() as u32 {
            if visitor.should_abort() {
                return;
            }
            // Every edge of a soft body counts as active.
            visitor.visit_triangle(
                self.face_vertices(i),
                0b111,
                id_creator.push_id(i, bits).id(),
            );
        }
    }
}

impl Shape for SoftBodyShape {
    fn shape_type(&self) -> ShapeType {
        ShapeType::SoftBody
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::SoftBody
    }
    fn user_data(&self) -> u64 {
        0
    }
    fn set_user_data(&mut self, _user_data: u64) {}
    fn local_bounds(&self) -> AABox {
        self.local_bounds
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        self.sub_shape_id_bits()
    }
    fn inner_radius(&self) -> f32 {
        0.0
    }
    fn mass_properties(&self) -> MassProperties {
        MassProperties::default()
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }
    fn material(&self, id: SubShapeId) -> &MaterialRef {
        let face = &self.settings.faces[self.face_index(id) as usize];
        &self.settings.materials[face.material_index as usize]
    }
    fn surface_normal(&self, id: SubShapeId, _local_surface_position: Vec3A) -> Vec3A {
        let [x1, x2, x3] = self.face_vertices(self.face_index(id));
        (x2 - x1).cross(x3 - x1).normalize_or(Vec3A::Y)
    }
    fn supporting_face(
        &self,
        id: SubShapeId,
        _direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        out.clear();
        for p in self.face_vertices(self.face_index(id)) {
            out.push(com_transform.transform_point3a(scale * p));
        }
    }
    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        triangle_queries::cast_ray(self, ray, id_creator, hit)
    }
    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        let mut settings = *settings;
        if self.with_back_faces() {
            settings.back_face_mode_triangles = BackFaceMode::CollideWithBackFaces;
        }
        triangle_queries::cast_ray_with_collector(
            self, ray, &settings, id_creator, collector, filter,
        );
    }
    /// A closed soft body contains the points that a ray upwards leaves an odd number of times.
    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        triangle_queries::collide_point_using_ray_cast(self, point, id_creator, collector, filter);
    }
    /// Soft bodies do not collide with each other.
    fn collide_soft_body_vertices(
        &self,
        _com_transform: &Affine3A,
        _scale: Vec3A,
        _vertices: &mut [super::SoftBodyVertex],
        _colliding_shape_index: i32,
    ) {
    }
    /// Every face, wherever `bounds` is.
    fn get_triangles(
        &self,
        _bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        let transform = Affine3A::from_rotation_translation(rotation, position_com.into())
            * Affine3A::from_scale(scale.into());
        for (i, f) in self.settings.faces.iter().enumerate() {
            let triangle = self
                .face_vertices(i as u32)
                .map(|p| transform.transform_point3a(p));
            if sink(
                &triangle,
                &self.settings.materials[f.material_index as usize],
            )
            .is_break()
            {
                return;
            }
        }
    }
    /// The volume of the faces, never submerged: soft bodies get no buoyancy.
    fn submerged_volume(
        &self,
        _com_transform: &Affine3A,
        _scale: Vec3A,
        _surface: &Plane,
    ) -> SubmergedVolume {
        SubmergedVolume {
            total_volume: self.volume(),
            ..Default::default()
        }
    }
    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: size_of::<Self>() + self.positions.len() * size_of::<Vec3A>(),
            num_triangles: self.settings.faces.len() as u32,
        }
    }
    fn volume(&self) -> f32 {
        self.settings
            .faces
            .iter()
            .map(|f| {
                let [x1, x2, x3] = f.vertex.map(|v| self.positions[v as usize]);
                x1.cross(x2).dot(x3)
            })
            .sum::<f32>()
            / 6.0
    }
}

fn soft_body_shape(shape: &dyn Shape) -> &SoftBodyShape {
    shape
        .downcast_ref::<SoftBodyShape>()
        .expect("shape has the registered type")
}

#[allow(clippy::too_many_arguments)]
fn collide_convex_vs_soft_body(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    let mut settings = *settings;
    if soft_body_shape(shape2).with_back_faces() {
        settings.back_face_mode = BackFaceMode::CollideWithBackFaces;
    }
    let collide = if shape1.sub_type() == ShapeSubType::Sphere {
        triangle_queries::collide_sphere_vs::<SoftBodyShape>
    } else {
        triangle_queries::collide_convex_vs::<SoftBodyShape>
    };
    collide(
        shape1,
        shape2,
        scale1,
        scale2,
        transform1,
        transform2,
        id_creator1,
        id_creator2,
        &settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn cast_convex_vs_soft_body(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let mut settings = *settings;
    if soft_body_shape(shape).with_back_faces() {
        settings.back_face_mode_triangles = BackFaceMode::CollideWithBackFaces;
    }
    let cast = if shape_cast.shape.sub_type() == ShapeSubType::Sphere {
        triangle_queries::cast_sphere_vs::<SoftBodyShape>
    } else {
        triangle_queries::cast_convex_vs::<SoftBodyShape>
    };
    cast(
        shape_cast,
        &settings,
        shape,
        scale,
        filter,
        transform2,
        id_creator1,
        id_creator2,
        collector,
    );
}

/// Convex shapes (with a sphere fast path) against soft bodies, both ways.
pub(crate) fn register(table: &mut DispatchTable) {
    for s in ShapeSubType::CONVEX {
        table.register_collide(s, ShapeSubType::SoftBody, collide_convex_vs_soft_body);
        table.register_cast(s, ShapeSubType::SoftBody, cast_convex_vs_soft_body);
        table.register_collide(ShapeSubType::SoftBody, s, reversed_collide_shape);
        table.register_cast(ShapeSubType::SoftBody, s, reversed_cast_shape);
    }
}
