//! Narrow phase of a broadphase pair during a step: cache reuse, shape collision, manifold
//! building and reduction, then handing manifolds to the contact manager.

use crate::body::{Body, BodyManager, BodyPair};
use crate::collision::{
    ActiveEdgeMode, CollectFacesMode, CollideShapeCollector, CollideShapeResult,
    CollideShapeSettings, CollisionCollector, ManifoldDraw, ShapeFilter, collide_shape_vs_shape,
    collide_shape_vs_shape_with_internal_edge_removal, manifold_between_two_faces,
    prune_contact_points,
};
use crate::contact::{
    ContactBatch, ContactConstraintManager, ContactManifold, ContactWriter, ValidateResult,
};
use crate::debug::{DebugDrawRecorder, StepDrawSettings, with_query_draw};
use crate::math::{Affine3A, RVec3, Vec3A, to_vec3a};
use crate::settings::PhysicsSettings;
use crate::shape::{Shape, SubShapeId, SubShapeIdCreator};

/// Collides the shapes of two bodies during the simulation. `transform1`/`transform2` are the
/// centers of mass relative to body 1's center of mass; hits go to `collector`.
pub type SimCollideBodyVsBody = fn(
    body1: &Body,
    body2: &Body,
    transform1: &Affine3A,
    transform2: &Affine3A,
    settings: &mut CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    shape_filter: &dyn ShapeFilter,
);

/// The default body vs body collision: the whole shapes through the dispatch table, without
/// internal edge hits when either body asks for enhanced internal edge removal.
pub fn default_sim_collide_body_vs_body(
    body1: &Body,
    body2: &Body,
    transform1: &Affine3A,
    transform2: &Affine3A,
    settings: &mut CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    shape_filter: &dyn ShapeFilter,
) {
    let collide =
        if body1.enhanced_internal_edge_removal() || body2.enhanced_internal_edge_removal() {
            settings.active_edge_mode = ActiveEdgeMode::CollideWithAll;
            collide_shape_vs_shape_with_internal_edge_removal
        } else {
            collide_shape_vs_shape
        };
    collide(
        &**body1.shape(),
        &**body2.shape(),
        Vec3A::ONE,
        Vec3A::ONE,
        transform1,
        transform2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        settings,
        collector,
        shape_filter,
    );
}

/// Decides per pair of (sub) shapes of two simulated bodies whether they collide.
pub trait SimShapeFilter: Send + Sync {
    #[allow(clippy::too_many_arguments)]
    fn should_collide(
        &self,
        body1: &Body,
        shape1: &dyn Shape,
        sub_shape_id1: SubShapeId,
        body2: &Body,
        shape2: &dyn Shape,
        sub_shape_id2: SubShapeId,
    ) -> bool;
}

/// Forwards shape filter calls to a [`SimShapeFilter`] with the bodies filled in.
pub(crate) struct SimShapeFilterWrapper<'a> {
    pub filter: Option<&'a dyn SimShapeFilter>,
    pub body1: &'a Body,
    pub body2: &'a Body,
}

impl ShapeFilter for SimShapeFilterWrapper<'_> {
    fn should_collide(&self, shape2: &dyn Shape, sub_shape_id2: SubShapeId) -> bool {
        self.filter.is_none_or(|f| {
            f.should_collide(
                self.body1,
                &**self.body1.shape(),
                SubShapeId::EMPTY,
                self.body2,
                shape2,
                sub_shape_id2,
            )
        })
    }

    fn should_collide_pair(
        &self,
        shape1: &dyn Shape,
        sub_shape_id1: SubShapeId,
        shape2: &dyn Shape,
        sub_shape_id2: SubShapeId,
    ) -> bool {
        self.filter.is_none_or(|f| {
            f.should_collide(
                self.body1,
                shape1,
                sub_shape_id1,
                self.body2,
                shape2,
                sub_shape_id2,
            )
        })
    }
}

/// What the validate callback said about a hit: whether to keep it and whether to stop.
fn validate(
    contacts: &ContactConstraintManager,
    validate_pair: &mut bool,
    body1: &Body,
    body2: &Body,
    hit: &CollideShapeResult,
) -> (bool, bool) {
    if !*validate_pair {
        return (true, false);
    }
    match contacts.validate_contact_point(body1, body2, body1.center_of_mass_position(), hit) {
        ValidateResult::AcceptContact => (true, false),
        ValidateResult::AcceptAllContactsForThisBodyPair => {
            *validate_pair = false;
            (true, false)
        }
        ValidateResult::RejectContact => (false, false),
        ValidateResult::RejectAllContactsForThisBodyPair => (false, true),
    }
}

/// Where the manifold building of a pair draws, if the step draws any of it.
fn manifold_draw<'a>(
    draw: &'a mut DebugDrawRecorder,
    settings: StepDrawSettings,
    base_offset: RVec3,
) -> Option<ManifoldDraw<'a>> {
    (settings.contact_point || settings.supporting_faces || settings.contact_point_reduction)
        .then_some(ManifoldDraw {
            renderer: draw,
            base_offset,
            settings,
        })
}

/// A manifold being built by merging hits with similar normals.
#[derive(Clone, Copy)]
pub(crate) struct ReductionManifold {
    manifold: ContactManifold,
    first_normal: Vec3A,
}

/// Most manifolds kept per body pair when reducing.
const MAX_MANIFOLDS: usize = 32;

struct ReductionCollector<'a> {
    contacts: &'a ContactConstraintManager,
    settings: &'a PhysicsSettings,
    body1: &'a Body,
    body2: &'a Body,
    validate_pair: bool,
    manifolds: &'a mut Vec<ReductionManifold>,
    early_out: f32,
    draw: &'a mut DebugDrawRecorder,
}

impl CollisionCollector<CollideShapeResult> for ReductionCollector<'_> {
    fn add_hit(&mut self, hit: &CollideShapeResult) {
        debug_assert!(self.body1.motion_type() >= self.body2.motion_type());
        let (keep, stop) = validate(
            self.contacts,
            &mut self.validate_pair,
            self.body1,
            self.body2,
            hit,
        );
        if stop {
            self.force_early_out();
        }
        if !keep {
            return;
        }
        let normal = hit.penetration_axis.normalize();
        let cos_max = self.settings.contact_normal_cos_max_delta_rotation;
        let index = match self
            .manifolds
            .iter()
            .position(|m| normal.dot(m.first_normal) >= cos_max)
        {
            Some(i) => {
                let m = &mut self.manifolds[i].manifold;
                m.world_space_normal += normal;
                m.penetration_depth = m.penetration_depth.max(hit.penetration_depth);
                i
            }
            None => {
                let fresh = ReductionManifold {
                    manifold: ContactManifold {
                        base_offset: self.body1.center_of_mass_position(),
                        world_space_normal: normal,
                        penetration_depth: hit.penetration_depth,
                        sub_shape_id1: hit.sub_shape_id1,
                        sub_shape_id2: hit.sub_shape_id2,
                        ..Default::default()
                    },
                    first_normal: normal,
                };
                if self.manifolds.len() == MAX_MANIFOLDS {
                    // Full: replace the shallowest manifold if this hit is deeper.
                    let (i, shallowest) = self
                        .manifolds
                        .iter()
                        .enumerate()
                        .min_by(|a, b| {
                            a.1.manifold
                                .penetration_depth
                                .total_cmp(&b.1.manifold.penetration_depth)
                        })
                        .unwrap();
                    if hit.penetration_depth < shallowest.manifold.penetration_depth {
                        return;
                    }
                    self.manifolds[i] = fresh;
                    i
                } else {
                    self.manifolds.push(fresh);
                    self.manifolds.len() - 1
                }
            }
        };
        let m = &mut self.manifolds[index];
        let mut draw = manifold_draw(self.draw, self.contacts.step_draw, m.manifold.base_offset);
        manifold_between_two_faces(
            hit.contact_point_on1,
            hit.contact_point_on2,
            hit.penetration_axis,
            self.settings.speculative_contact_distance + self.settings.manifold_tolerance,
            &hit.shape1_face,
            &hit.shape2_face,
            &mut m.manifold.relative_contact_points_on1,
            &mut m.manifold.relative_contact_points_on2,
            draw.as_mut(),
        );
        // Prune early so the next hit cannot overflow the point arrays.
        if m.manifold.relative_contact_points_on1.len() > 32 {
            prune_contact_points(
                m.first_normal,
                &mut m.manifold.relative_contact_points_on1,
                &mut m.manifold.relative_contact_points_on2,
                draw.as_mut(),
            );
        }
    }

    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }

    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

struct NonReductionCollector<'a, 'w> {
    writer: &'a mut ContactWriter<'w>,
    settings: &'a PhysicsSettings,
    body1: &'a Body,
    body2: &'a Body,
    body_pair: u32,
    validate_pair: bool,
    link_and_activate: bool,
    early_out: f32,
}

impl CollisionCollector<CollideShapeResult> for NonReductionCollector<'_, '_> {
    fn add_hit(&mut self, hit: &CollideShapeResult) {
        debug_assert!(self.body1.motion_type() >= self.body2.motion_type());
        let (keep, stop) = validate(
            self.writer.mgr,
            &mut self.validate_pair,
            self.body1,
            self.body2,
            hit,
        );
        if stop {
            self.force_early_out();
        }
        if !keep {
            return;
        }
        let mut manifold = ContactManifold {
            base_offset: self.body1.center_of_mass_position(),
            world_space_normal: hit.penetration_axis.normalize(),
            penetration_depth: hit.penetration_depth,
            sub_shape_id1: hit.sub_shape_id1,
            sub_shape_id2: hit.sub_shape_id2,
            ..Default::default()
        };
        let out = &mut *self.writer.out;
        let mut draw = manifold_draw(
            &mut out.draw,
            self.writer.mgr.step_draw,
            manifold.base_offset,
        );
        manifold_between_two_faces(
            hit.contact_point_on1,
            hit.contact_point_on2,
            hit.penetration_axis,
            self.settings.speculative_contact_distance + self.settings.manifold_tolerance,
            &hit.shape1_face,
            &hit.shape2_face,
            &mut manifold.relative_contact_points_on1,
            &mut manifold.relative_contact_points_on2,
            draw.as_mut(),
        );
        if manifold.relative_contact_points_on1.len() > 4 {
            prune_contact_points(
                manifold.world_space_normal,
                &mut manifold.relative_contact_points_on1,
                &mut manifold.relative_contact_points_on2,
                draw.as_mut(),
            );
        }
        self.writer.add_contact_constraint(
            &mut self.link_and_activate,
            self.body_pair,
            self.body1,
            self.body2,
            &manifold,
        );
    }

    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }

    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

/// Everything the narrow phase of one pair reads besides the bodies.
pub(crate) struct NarrowPhase<'a> {
    pub settings: &'a PhysicsSettings,
    pub sim_collide: SimCollideBodyVsBody,
    pub sim_shape_filter: Option<&'a dyn SimShapeFilter>,
}

impl NarrowPhase<'_> {
    /// Finds the contacts of a broadphase pair (`body_a` is active) and adds them to `out`.
    pub fn process_body_pair(
        &self,
        bodies: &BodyManager,
        contacts: &ContactConstraintManager,
        out: &mut ContactBatch,
        manifolds: &mut Vec<ReductionManifold>,
        pair: BodyPair,
    ) {
        let mut body1 = bodies.get(pair.body_a).expect("pair body exists");
        let mut body2 = bodies.get(pair.body_b).expect("pair body exists");
        debug_assert!(body1.is_active());
        // Soft bodies are simulated after the rigid bodies; touching one wakes it.
        if body2.is_soft_body() {
            if !body2.is_active() {
                out.to_activate.push(pair.body_b);
            }
            return;
        }
        let mut writer = ContactWriter { mgr: contacts, out };

        // Collide in the space of the body with the higher motion type (a small moving body vs a
        // huge static one stays accurate); equal types put the lower id first.
        if body1.motion_type() < body2.motion_type()
            || (body1.motion_type() == body2.motion_type() && pair.body_b < pair.body_a)
        {
            std::mem::swap(&mut body1, &mut body2);
        }

        let settings = self.settings;
        if settings.use_body_pair_contact_cache
            && !(body1.is_collision_cache_invalid() || body2.is_collision_cache_invalid())
            && writer.get_contacts_from_cache(body1, body2)
        {
            return;
        }

        // Remembered even when nothing is found, so the cache knows the pair was apart.
        let Some(body_pair) = writer.add_body_pair(body1, body2) else {
            return;
        };

        let mut collide_settings = CollideShapeSettings {
            collect_faces_mode: CollectFacesMode::CollectFaces,
            active_edge_mode: if settings.check_active_edges {
                ActiveEdgeMode::CollideOnlyWithActive
            } else {
                ActiveEdgeMode::CollideWithAll
            },
            max_separation_distance: if body1.is_sensor() || body2.is_sensor() {
                0.0
            } else {
                settings.speculative_contact_distance
            },
            active_edge_movement_direction: body1.linear_velocity() - body2.linear_velocity(),
            internal_edge_removal_vertex_tolerance_sq: settings
                .internal_edge_removal_vertex_tolerance_sq,
            ..Default::default()
        };
        let filter = SimShapeFilterWrapper {
            filter: self.sim_shape_filter,
            body1,
            body2,
        };

        // Relative to body 1's center of mass, which keeps double precision worlds accurate.
        let offset = body1.center_of_mass_position();
        let step_draw = contacts.step_draw;
        let draw_queries = step_draw.internal_edge_removal || step_draw.height_field_walk;
        let transform1 = Affine3A::from_quat(body1.rotation());
        let transform2 = Affine3A::from_rotation_translation(
            body2.rotation(),
            to_vec3a(body2.center_of_mass_position() - offset).into(),
        );

        if settings.use_manifold_reduction && body1.use_manifold_reduction_with_body(body2) {
            manifolds.clear();
            let mut collector = ReductionCollector {
                contacts,
                settings,
                body1,
                body2,
                validate_pair: true,
                manifolds,
                early_out: f32::MAX,
                draw: &mut writer.out.draw,
            };
            let ((), mut drawn) = with_query_draw(draw_queries, step_draw, offset, || {
                (self.sim_collide)(
                    body1,
                    body2,
                    &transform1,
                    &transform2,
                    &mut collide_settings,
                    &mut collector,
                    &filter,
                )
            });
            writer.out.draw.backend.append(&mut drawn);
            let mut link_and_activate = true;
            for m in manifolds.iter_mut() {
                let m = &mut m.manifold;
                // The normal is a sum over the merged hits.
                m.world_space_normal = m.world_space_normal.normalize();
                if m.relative_contact_points_on1.len() > 4 {
                    let mut draw =
                        manifold_draw(&mut writer.out.draw, contacts.step_draw, m.base_offset);
                    prune_contact_points(
                        m.world_space_normal,
                        &mut m.relative_contact_points_on1,
                        &mut m.relative_contact_points_on2,
                        draw.as_mut(),
                    );
                }
                writer.add_contact_constraint(&mut link_and_activate, body_pair, body1, body2, m);
            }
        } else {
            let mut collector = NonReductionCollector {
                writer: &mut writer,
                settings,
                body1,
                body2,
                body_pair,
                validate_pair: true,
                link_and_activate: true,
                early_out: f32::MAX,
            };
            let ((), mut drawn) = with_query_draw(draw_queries, step_draw, offset, || {
                (self.sim_collide)(
                    body1,
                    body2,
                    &transform1,
                    &transform2,
                    &mut collide_settings,
                    &mut collector,
                    &filter,
                )
            });
            writer.out.draw.backend.append(&mut drawn);
        }
    }
}
