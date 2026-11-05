use crate::body::{BodyId, BodyManager, BodyPair};
use crate::broadphase::{
    AABoxCast, BroadPhaseCastResult, BroadPhaseQuery, BroadPhaseShapeCastResult,
};
use crate::collision::{CollisionCollector, RayCast};
use crate::geometry::ray::{RayInvDirection, ray_aabox};
use crate::geometry::{AABox, OrientedBox};
use crate::layers::{
    BroadPhaseLayer, BroadPhaseLayerFilter, ObjectLayer, ObjectLayerFilter, ObjectLayerPairFilter,
    ObjectVsBroadPhaseLayerFilter,
};
use crate::math::Vec3A;

#[derive(Clone, Copy, Debug)]
struct Entry {
    id: BodyId,
    bounds: AABox,
    object_layer: ObjectLayer,
    broad_phase_layer: BroadPhaseLayer,
}

/// Tests every body against every query. Slow but obviously right: the reference the quad
/// tree is checked against. Bounds and layers are copied in on add and on notify.
#[derive(Clone, Debug, Default)]
pub struct BroadPhaseBruteForce {
    entries: Vec<Entry>,
}

impl BroadPhaseBruteForce {
    pub fn new() -> Self {
        Self::default()
    }

    fn entry(bodies: &BodyManager, id: BodyId) -> Entry {
        let b = bodies.get(id).expect("unknown body");
        Entry {
            id,
            bounds: *b.world_space_bounds(),
            object_layer: b.object_layer(),
            broad_phase_layer: b.broad_phase_layer(),
        }
    }

    pub fn add_bodies(&mut self, bodies: &BodyManager, ids: &[BodyId]) {
        self.entries
            .extend(ids.iter().map(|&id| Self::entry(bodies, id)));
    }

    pub fn remove_bodies(&mut self, ids: &[BodyId]) {
        self.entries.retain(|e| !ids.contains(&e.id));
    }

    pub fn notify_bodies_aabb_changed(&mut self, bodies: &BodyManager, ids: &[BodyId]) {
        self.notify_bodies_layer_changed(bodies, ids);
    }

    pub fn notify_bodies_layer_changed(&mut self, bodies: &BodyManager, ids: &[BodyId]) {
        for e in self.entries.iter_mut().filter(|e| ids.contains(&e.id)) {
            *e = Self::entry(bodies, e.id);
        }
    }

    pub fn find_colliding_pairs(
        &self,
        bodies: &BodyManager,
        active: &[BodyId],
        speculative_distance: f32,
        obj_vs_bp: &dyn ObjectVsBroadPhaseLayerFilter,
        pair_filter: &dyn ObjectLayerPairFilter,
        collector: &mut dyn CollisionCollector<BodyPair>,
    ) {
        for &id1 in active {
            let body1 = bodies.get(id1).expect("active body exists");
            let mut bounds1 = *body1.world_space_bounds();
            bounds1.expand_by(Vec3A::splat(speculative_distance));
            for e in &self.entries {
                let body2 = bodies.get(e.id).expect("body exists");
                if obj_vs_bp.should_collide(body1.object_layer(), body2.broad_phase_layer())
                    && body1.find_colliding_pairs_can_collide(body2)
                    && pair_filter.should_collide(body1.object_layer(), body2.object_layer())
                    && bounds1.overlaps(body2.world_space_bounds())
                {
                    collector.add_hit(&BodyPair {
                        body_a: id1,
                        body_b: e.id,
                    });
                }
            }
        }
    }

    fn passing<'a>(
        &'a self,
        bp_filter: &'a dyn BroadPhaseLayerFilter,
        object_filter: &'a dyn ObjectLayerFilter,
    ) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries.iter().filter(move |e| {
            bp_filter.should_collide(e.broad_phase_layer)
                && object_filter.should_collide(e.object_layer)
        })
    }

    fn collide(
        &self,
        test: impl Fn(&AABox) -> bool,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        for e in self.passing(bp_filter, object_filter) {
            if test(&e.bounds) {
                collector.add_hit(&e.id);
                if collector.should_early_out() {
                    break;
                }
            }
        }
    }
}

impl BroadPhaseQuery for BroadPhaseBruteForce {
    fn cast_ray(
        &self,
        ray: &RayCast,
        collector: &mut dyn CollisionCollector<BroadPhaseCastResult>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        let inv = RayInvDirection::new(ray.direction);
        for e in self.passing(bp_filter, object_filter) {
            let fraction = ray_aabox(ray.origin, &inv, e.bounds.min, e.bounds.max);
            if fraction < collector.early_out_fraction() {
                collector.add_hit(&BroadPhaseCastResult {
                    body_id: e.id,
                    fraction,
                });
                if collector.should_early_out() {
                    break;
                }
            }
        }
    }

    fn collide_aabox(
        &self,
        aabox: &AABox,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        self.collide(|b| b.overlaps(aabox), collector, bp_filter, object_filter);
    }

    fn collide_sphere(
        &self,
        center: Vec3A,
        radius: f32,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        let radius_sq = radius * radius;
        self.collide(
            |b| b.sq_distance_to(center) <= radius_sq,
            collector,
            bp_filter,
            object_filter,
        );
    }

    fn collide_point(
        &self,
        point: Vec3A,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        self.collide(|b| b.contains(point), collector, bp_filter, object_filter);
    }

    fn collide_oriented_box(
        &self,
        obox: &OrientedBox,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        self.collide(
            |b| obox.overlaps_aabox(b, 1.0e-6),
            collector,
            bp_filter,
            object_filter,
        );
    }

    fn cast_aabox(
        &self,
        cast: &AABoxCast,
        collector: &mut dyn CollisionCollector<BroadPhaseShapeCastResult>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        let origin = cast.aabox.center();
        let extent = cast.aabox.extent();
        let inv = RayInvDirection::new(cast.direction);
        for e in self.passing(bp_filter, object_filter) {
            let fraction = ray_aabox(origin, &inv, e.bounds.min - extent, e.bounds.max + extent);
            if fraction < collector.positive_early_out_fraction() {
                collector.add_hit(&BroadPhaseShapeCastResult {
                    body_id: e.id,
                    fraction,
                });
                if collector.should_early_out() {
                    break;
                }
            }
        }
    }

    fn bounds(&self) -> AABox {
        let mut b = AABox::EMPTY;
        for e in &self.entries {
            b.encapsulate_box(&e.bounds);
        }
        b
    }
}
