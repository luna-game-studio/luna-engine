//! Soft bodies against rigid bodies: finding the bodies a soft body may touch, the contact
//! listener, and the manifold handed to it.

use crate::body::{Body, BodyId, BodyManager, MotionType};
use crate::broadphase::{BroadPhaseQuadTree, BroadPhaseQuery};
use crate::collision::{AllHitCollector, CollisionCollector};
use crate::contact::CombineFunction;
use crate::layers::{
    DefaultBroadPhaseLayerFilter, DefaultObjectLayerFilter, ObjectLayerPairFilter,
    ObjectVsBroadPhaseLayerFilter,
};
use crate::math::{Affine3A, Mat3A, Vec3A, to_vec3a};
use crate::query::TransformedShape;
use crate::shape::{ShapeRef, SubShapeId, SubShapeIdCreator};
use crate::step::{SimShapeFilter, SimShapeFilterWrapper};

use super::SoftBodyVertex;

/// Answer of [`SoftBodyContactListener::on_soft_body_contact_validate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoftBodyValidateResult {
    AcceptContact,
    RejectContact,
}

/// How every vertex of a soft body responds to one other body. Filled with the defaults before
/// the listener sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoftBodyContactSettings {
    /// Scales the inverse mass of the soft body's vertices (0 = infinite mass, 2 = half the
    /// mass). Keep it the same over time for a pair.
    pub inv_mass_scale1: f32,
    /// Scales the inverse mass of the other body.
    pub inv_mass_scale2: f32,
    /// Scales the inverse inertia of the other body (usually the same as `inv_mass_scale2`).
    pub inv_inertia_scale2: f32,
    /// Report the contact but give no collision response.
    pub is_sensor: bool,
}

impl Default for SoftBodyContactSettings {
    fn default() -> Self {
        Self {
            inv_mass_scale1: 1.0,
            inv_mass_scale2: 1.0,
            inv_inertia_scale2: 1.0,
            is_sensor: false,
        }
    }
}

/// Receives the contacts of soft bodies with rigid bodies. Called from many threads during the
/// soft body phase of a step.
pub trait SoftBodyContactListener: Send + Sync {
    /// The bounds of the soft body overlap those of `other` (vertices may still not touch it).
    /// `settings` may be changed for every vertex vs this body; rejecting skips the body.
    fn on_soft_body_contact_validate(
        &self,
        _soft_body: &Body,
        _other: &Body,
        _settings: &mut SoftBodyContactSettings,
    ) -> SoftBodyValidateResult {
        SoftBodyValidateResult::AcceptContact
    }

    /// Once per step for a soft body that touched something, after its vertices were solved.
    fn on_soft_body_contact_added(&self, _soft_body: &Body, _manifold: &SoftBodyManifold) {}
}

/// A leaf shape of a body a soft body may touch, relative to the soft body's center of mass.
#[derive(Clone, Debug)]
pub(crate) struct LeafShape {
    pub transform: Affine3A,
    pub scale: Vec3A,
    pub shape: ShapeRef,
}

/// A rigid body a soft body may collide with, and the velocity the soft body gives it.
/// Velocities, inertia and transform are in the space of the soft body.
#[derive(Clone, Debug)]
pub(crate) struct CollidingShape {
    pub com_transform: Affine3A,
    /// Range in `SoftBodyCollisions::leaves`.
    pub leaves: (u32, u32),
    pub body_id: BodyId,
    pub motion_type: MotionType,
    pub inv_mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub soft_body_inv_mass_scale: f32,
    pub update_velocities: bool,
    pub inv_inertia: Mat3A,
    pub linear_velocity: Vec3A,
    pub angular_velocity: Vec3A,
    pub original_linear_velocity: Vec3A,
    pub original_angular_velocity: Vec3A,
}

impl CollidingShape {
    pub fn point_velocity(&self, point_relative_to_com: Vec3A) -> Vec3A {
        self.linear_velocity + self.angular_velocity.cross(point_relative_to_com)
    }
}

/// A sensor whose bounds overlap a soft body.
#[derive(Clone, Debug)]
pub(crate) struct CollidingSensor {
    /// Range in `SoftBodyCollisions::leaves`.
    pub leaves: (u32, u32),
    pub body_id: BodyId,
    pub has_contact: bool,
}

/// What one soft body may collide with this step. Reused every step.
#[derive(Default)]
pub(crate) struct SoftBodyCollisions {
    pub shapes: Vec<CollidingShape>,
    pub sensors: Vec<CollidingSensor>,
    pub leaves: Vec<LeafShape>,
    hits: AllHitCollector<BodyId>,
    /// Scratch vertices for sensor tests.
    pub sensor_vertices: Vec<SoftBodyVertex>,
}

impl SoftBodyCollisions {
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.sensors.clear();
        self.leaves.clear();
    }

    pub fn leaves(&self, range: (u32, u32)) -> &[LeafShape] {
        &self.leaves[range.0 as usize..range.1 as usize]
    }

    #[cfg(test)]
    pub fn capacities(&self) -> [usize; 5] {
        [
            self.shapes.capacity(),
            self.sensors.capacity(),
            self.leaves.capacity(),
            self.hits.hits.capacity(),
            self.sensor_vertices.capacity(),
        ]
    }
}

/// Everything finding the colliding bodies of a soft body reads.
pub(crate) struct CollideContext<'a> {
    pub bodies: &'a BodyManager,
    pub broad_phase: &'a BroadPhaseQuadTree,
    pub obj_vs_bp: &'a dyn ObjectVsBroadPhaseLayerFilter,
    pub pair_filter: &'a dyn ObjectLayerPairFilter,
    pub listener: Option<&'a dyn SoftBodyContactListener>,
    pub combine_friction: CombineFunction,
    pub combine_restitution: CombineFunction,
    pub sim_shape_filter: Option<&'a dyn SimShapeFilter>,
}

struct LeafCollector<'a> {
    leaves: &'a mut Vec<LeafShape>,
}

impl CollisionCollector<TransformedShape> for LeafCollector<'_> {
    fn add_hit(&mut self, hit: &TransformedShape) {
        self.leaves.push(LeafShape {
            transform: Affine3A::from_rotation_translation(
                hit.shape_rotation,
                to_vec3a(hit.shape_position_com).into(),
            ),
            scale: hit.shape_scale,
            shape: hit.shape.clone(),
        });
    }
    fn early_out_fraction(&self) -> f32 {
        f32::MAX
    }
    fn reset_early_out_fraction(&mut self, _: f32) {}
}

impl CollideContext<'_> {
    /// Finds the rigid bodies and sensors whose leaf shapes may touch `soft_body` this step
    /// (sorted by body id, so the result does not depend on the broadphase layout).
    pub fn determine_colliding_shapes(&self, soft_body: &Body, out: &mut SoftBodyCollisions) {
        out.clear();
        let soft = soft_body.soft_body().expect("a soft body");
        let mut local_bounds = *soft.local_bounds();
        local_bounds.encapsulate_box(soft.local_predicted_bounds());
        local_bounds.expand_by(Vec3A::splat(soft.vertex_radius()));
        let com = soft_body.center_of_mass_transform();
        let world_bounds = local_bounds.transformed(&com);

        let layer = soft_body.object_layer();
        out.hits.reset();
        self.broad_phase.collide_aabox(
            &world_bounds,
            &mut out.hits,
            &DefaultBroadPhaseLayerFilter::new(self.obj_vs_bp, layer),
            &DefaultObjectLayerFilter::new(self.pair_filter, layer),
        );
        out.hits.hits.sort_unstable();

        let inverse_rotation = soft_body.rotation().conjugate();
        let inverse_matrix = Mat3A::from_quat(inverse_rotation);
        for k in 0..out.hits.hits.len() {
            let id = out.hits.hits[k];
            let Some(body) = self.bodies.get(id) else {
                continue;
            };
            // Soft bodies do not collide with each other. The broadphase grows bounds of moving
            // bodies, so check that the bounds really overlap.
            if body.is_soft_body()
                || !soft_body
                    .collision_group()
                    .can_collide(body.collision_group())
                || !world_bounds.overlaps(body.world_space_bounds())
            {
                continue;
            }
            let mut settings = SoftBodyContactSettings {
                is_sensor: body.is_sensor(),
                ..Default::default()
            };
            match self.listener {
                // Without a listener nobody hears about sensors.
                None if settings.is_sensor => continue,
                None => {}
                Some(listener) => {
                    if listener.on_soft_body_contact_validate(soft_body, body, &mut settings)
                        != SoftBodyValidateResult::AcceptContact
                    {
                        continue;
                    }
                    // Nothing would happen.
                    if !settings.is_sensor
                        && settings.inv_mass_scale1 == 0.0
                        && (body.motion_type() != MotionType::Dynamic
                            || settings.inv_mass_scale2 == 0.0)
                    {
                        continue;
                    }
                }
            }

            // The body relative to the soft body.
            let rotation = inverse_rotation * body.rotation();
            let translation = inverse_matrix
                * to_vec3a(body.center_of_mass_position() - soft_body.center_of_mass_position());
            let com_transform = Affine3A {
                matrix3: inverse_matrix * Mat3A::from_quat(body.rotation()),
                translation,
            };

            let filter = SimShapeFilterWrapper {
                filter: self.sim_shape_filter,
                body1: soft_body,
                body2: body,
            };
            let start = out.leaves.len() as u32;
            body.shape().collect_transformed_shapes(
                body.shape(),
                &local_bounds,
                translation,
                rotation,
                Vec3A::ONE,
                SubShapeIdCreator::new(),
                &mut LeafCollector {
                    leaves: &mut out.leaves,
                },
                &filter,
            );
            let leaves = (start, out.leaves.len() as u32);
            if leaves.0 == leaves.1 {
                continue;
            }

            if settings.is_sensor {
                out.sensors.push(CollidingSensor {
                    leaves,
                    body_id: id,
                    has_contact: false,
                });
                continue;
            }
            let motion_type = body.motion_type();
            let mut cs = CollidingShape {
                com_transform,
                leaves,
                body_id: id,
                motion_type,
                inv_mass: 0.0,
                friction: (self.combine_friction)(
                    soft_body,
                    SubShapeId::EMPTY,
                    body,
                    SubShapeId::EMPTY,
                ),
                restitution: (self.combine_restitution)(
                    soft_body,
                    SubShapeId::EMPTY,
                    body,
                    SubShapeId::EMPTY,
                ),
                soft_body_inv_mass_scale: settings.inv_mass_scale1,
                update_velocities: false,
                inv_inertia: Mat3A::ZERO,
                linear_velocity: Vec3A::ZERO,
                angular_velocity: Vec3A::ZERO,
                original_linear_velocity: Vec3A::ZERO,
                original_angular_velocity: Vec3A::ZERO,
            };
            if motion_type == MotionType::Dynamic {
                let mp = body.motion_properties().expect("dynamic bodies move");
                cs.inv_mass = settings.inv_mass_scale2 * mp.inverse_mass();
                cs.inv_inertia = settings.inv_inertia_scale2
                    * mp.inverse_inertia_for_rotation(&com_transform.matrix3);
                cs.linear_velocity = inverse_matrix * mp.linear_velocity();
                cs.angular_velocity = inverse_matrix * mp.angular_velocity();
                cs.original_linear_velocity = cs.linear_velocity;
                cs.original_angular_velocity = cs.angular_velocity;
            }
            out.shapes.push(cs);
        }
    }
}

/// Which vertices of a soft body touched what in the last update; handed to
/// [`SoftBodyContactListener::on_soft_body_contact_added`].
pub struct SoftBodyManifold<'a> {
    pub(crate) vertices: &'a [SoftBodyVertex],
    pub(crate) collisions: &'a SoftBodyCollisions,
    pub(crate) ccd_contacts: &'a [BodyId],
}

/// `colliding_shape_index` of a vertex hit by a swept rigid body: -2 - the index of that body in
/// the soft body's list of swept contacts.
pub(crate) fn ccd_contact_index(k: usize) -> i32 {
    -2 - k as i32
}

impl SoftBodyManifold<'_> {
    pub fn vertices(&self) -> &[SoftBodyVertex] {
        self.vertices
    }

    pub fn has_contact(&self, vertex: &SoftBodyVertex) -> bool {
        vertex.has_contact
    }

    /// The contact point relative to the soft body's center of mass.
    pub fn local_contact_point(&self, vertex: &SoftBodyVertex) -> Vec3A {
        vertex.position
            - vertex.collision_plane.signed_distance(vertex.position)
                * vertex.collision_plane.normal()
    }

    /// The contact normal (pointing into the other body), relative to the soft body.
    pub fn contact_normal(&self, vertex: &SoftBodyVertex) -> Vec3A {
        -vertex.collision_plane.normal()
    }

    /// The body the vertex touched (`BodyId::INVALID` when none).
    pub fn contact_body_id(&self, vertex: &SoftBodyVertex) -> BodyId {
        if !vertex.has_contact {
            return BodyId::INVALID;
        }
        match vertex.colliding_shape_index {
            i if i >= 0 => self.collisions.shapes[i as usize].body_id,
            i => self.ccd_contacts[(-2 - i) as usize],
        }
    }

    pub fn num_sensor_contacts(&self) -> usize {
        self.collisions.sensors.len()
    }

    pub fn sensor_contact_body_id(&self, index: usize) -> BodyId {
        self.collisions.sensors[index].body_id
    }
}
