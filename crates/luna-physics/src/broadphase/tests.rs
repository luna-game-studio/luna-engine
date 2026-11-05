use std::sync::Arc;

use super::*;
use crate::body::{Body, BodyCreationSettings, BodyManager, BodyPair, MotionType};
use crate::collision::AllHitCollector;
use crate::layers::tests::{bp_layers, layers, test_layer_setup};
use crate::layers::{
    BroadPhaseLayerInterface, NoFilter, ObjectLayer, SpecifiedBroadPhaseLayerFilter,
    SpecifiedObjectLayerFilter,
};
use crate::math::{Affine3A, Quat, to_rvec3};
use crate::shape::{BoxShape, ShapeRef};
use crate::test_util::{TestRandom, assert_approx};

fn create(
    bodies: &mut BodyManager,
    bp: &dyn BroadPhaseLayerInterface,
    shape: ShapeRef,
    position: Vec3A,
    motion: MotionType,
    layer: ObjectLayer,
) -> BodyId {
    let s = BodyCreationSettings::new(shape, to_rvec3(position), Quat::IDENTITY, motion, layer);
    bodies.add_body(Body::new(&s, bp)).unwrap()
}

fn mark_added(bodies: &mut BodyManager, ids: &[BodyId]) {
    for &id in ids {
        bodies.get_mut(id).unwrap().set_in_broad_phase(true);
    }
}

fn ray_hits(
    bp: &dyn BroadPhaseQuery,
    origin: Vec3A,
    direction: Vec3A,
) -> Vec<BroadPhaseCastResult> {
    let mut c = AllHitCollector::new();
    bp.cast_ray(
        &RayCast::new(origin, direction),
        &mut c,
        &NoFilter,
        &NoFilter,
    );
    c.hits
}

#[test]
fn rays_see_moved_bodies_at_both_places_until_the_tree_is_optimized() {
    let (bp_interface, _, _) = test_layer_setup();
    let mut bodies = BodyManager::new(1);
    let mut bp = BroadPhaseQuadTree::new(&bp_interface);
    let shape: ShapeRef = Arc::new(BoxShape::new(Vec3A::ONE, 0.05));
    let id = create(
        &mut bodies,
        &bp_interface,
        shape,
        Vec3A::ZERO,
        MotionType::Static,
        layers::NON_MOVING,
    );
    bp.add_bodies(&bodies, &[id]);
    mark_added(&mut bodies, &[id]);

    let down = Vec3A::new(0.0, -2.0, 0.0);
    let hit_at = |bp: &BroadPhaseQuadTree, x: f32| {
        let hits = ray_hits(bp, Vec3A::new(x, 2.0, 0.0), down);
        assert!(hits.len() <= 1);
        hits.first()
            .map(|h| {
                assert_eq!(h.body_id, id);
                assert_approx(h.fraction, 0.5, 1.0e-6);
            })
            .is_some()
    };
    assert_eq!(
        [hit_at(&bp, 0.0), hit_at(&bp, 2.0), hit_at(&bp, 4.0)],
        [true, false, false]
    );

    let move_to = |bp: &mut BroadPhaseQuadTree, bodies: &mut BodyManager, x: f32| {
        let b = bodies.get_mut(id).unwrap();
        b.set_position_and_rotation_internal(to_rvec3(Vec3A::new(x, 0.0, 0.0)), Quat::IDENTITY);
        bp.notify_bodies_aabb_changed(bodies, &[id]);
    };
    move_to(&mut bp, &mut bodies, 2.0);
    // Bounds only grow: both the old and the new place hit.
    assert_eq!(
        [hit_at(&bp, 0.0), hit_at(&bp, 2.0), hit_at(&bp, 4.0)],
        [true, true, false]
    );

    bp.optimize(&bodies);
    assert_eq!(
        [hit_at(&bp, 0.0), hit_at(&bp, 2.0), hit_at(&bp, 4.0)],
        [false, true, false]
    );

    move_to(&mut bp, &mut bodies, 4.0);
    assert_eq!(
        [hit_at(&bp, 0.0), hit_at(&bp, 2.0), hit_at(&bp, 4.0)],
        [false, true, true]
    );

    bp.optimize(&bodies);
    assert_eq!(
        [hit_at(&bp, 0.0), hit_at(&bp, 2.0), hit_at(&bp, 4.0)],
        [false, false, true]
    );
    bp.validate(&bodies);
}

/// Bodies, both broadphases and the layer setup, driven through random edits.
struct Scene {
    bodies: BodyManager,
    tree: BroadPhaseQuadTree,
    brute: BroadPhaseBruteForce,
    bp_interface: crate::layers::BroadPhaseLayerInterfaceTable,
    obj_vs_bp: crate::layers::ObjectVsBroadPhaseLayerFilterTable,
    pairs: crate::layers::ObjectLayerPairFilterTable,
    added: Vec<BodyId>,
    pending: Vec<BodyId>,
    rng: TestRandom,
}

const LAYERS: [ObjectLayer; 6] = [
    layers::NON_MOVING,
    layers::MOVING,
    layers::MOVING2,
    layers::HQ_DEBRIS,
    layers::LQ_DEBRIS,
    layers::SENSOR,
];

impl Scene {
    fn new(seed: u64) -> Self {
        let (bp_interface, obj_vs_bp, pairs) = test_layer_setup();
        Self {
            bodies: BodyManager::new(4096),
            tree: BroadPhaseQuadTree::new(&bp_interface),
            brute: BroadPhaseBruteForce::new(),
            bp_interface,
            obj_vs_bp,
            pairs,
            added: Vec::new(),
            pending: Vec::new(),
            rng: TestRandom::new(seed),
        }
    }

    fn random_point(&mut self) -> Vec3A {
        let r = &mut self.rng;
        Vec3A::new(
            r.range(-50.0, 50.0),
            r.range(-50.0, 50.0),
            r.range(-50.0, 50.0),
        )
    }

    fn create_bodies(&mut self, n: usize) {
        for _ in 0..n {
            let half = Vec3A::new(
                self.rng.range(0.1, 4.0),
                self.rng.range(0.1, 4.0),
                self.rng.range(0.1, 4.0),
            );
            let p = self.random_point();
            let layer = LAYERS[(self.rng.next_u64() % LAYERS.len() as u64) as usize];
            let motion = if layer == layers::NON_MOVING {
                MotionType::Static
            } else {
                MotionType::Dynamic
            };
            let shape: ShapeRef = Arc::new(BoxShape::new(half, 0.05));
            let id = create(
                &mut self.bodies,
                &self.bp_interface,
                shape,
                p,
                motion,
                layer,
            );
            self.pending.push(id);
        }
    }

    /// Adds the pending bodies as one batch, or one at a time.
    fn add_pending(&mut self, one_by_one: bool) {
        let ids = std::mem::take(&mut self.pending);
        if one_by_one {
            for &id in &ids {
                self.tree.add_bodies(&self.bodies, &[id]);
            }
        } else {
            let state = self.tree.add_bodies_prepare(&self.bodies, &ids);
            self.tree.add_bodies_finalize(state);
        }
        self.brute.add_bodies(&self.bodies, &ids);
        mark_added(&mut self.bodies, &ids);
        self.added.extend(ids);
    }

    fn pick(&mut self, n: usize) -> Vec<BodyId> {
        let mut picked = Vec::new();
        for _ in 0..n.min(self.added.len()) {
            let id = self.added[(self.rng.next_u64() % self.added.len() as u64) as usize];
            if !picked.contains(&id) {
                picked.push(id);
            }
        }
        picked
    }

    fn move_bodies(&mut self, n: usize) {
        let ids = self.pick(n);
        for &id in &ids {
            let p = self.random_point();
            let q = self.rng.rotation();
            self.bodies
                .get_mut(id)
                .unwrap()
                .set_position_and_rotation_internal(to_rvec3(p), q);
        }
        self.tree.notify_bodies_aabb_changed(&self.bodies, &ids);
        self.brute.notify_bodies_aabb_changed(&self.bodies, &ids);
    }

    fn remove_bodies(&mut self, n: usize) {
        let ids = self.pick(n);
        self.tree.remove_bodies(&ids);
        self.brute.remove_bodies(&ids);
        for &id in &ids {
            self.bodies.get_mut(id).unwrap().set_in_broad_phase(false);
            self.bodies.deactivate_bodies(&[id]);
            self.bodies.remove_body(id).unwrap();
        }
        self.added.retain(|id| !ids.contains(id));
    }

    fn change_layers(&mut self, n: usize) {
        let ids = self.pick(n);
        for &id in &ids {
            // Moving layers only, so static bodies stay static.
            let layer = LAYERS[1 + (self.rng.next_u64() % (LAYERS.len() as u64 - 1)) as usize];
            let b = self.bodies.get_mut(id).unwrap();
            if !b.is_static() {
                b.set_object_layer_internal(layer, &self.bp_interface);
            }
        }
        self.tree.notify_bodies_layer_changed(&self.bodies, &ids);
        self.brute.notify_bodies_layer_changed(&self.bodies, &ids);
    }

    fn activate_some(&mut self, n: usize) {
        let ids = self.pick(n);
        self.bodies.activate_bodies(&ids);
    }

    /// Runs every query type with random parameters on both broadphases. With `exact` the hit
    /// sets must match; otherwise the tree may report extra bodies (grown bounds) but no fewer.
    fn compare_queries(&mut self, exact: bool) {
        self.tree.validate(&self.bodies);
        for _ in 0..20 {
            let bp_filter = SpecifiedBroadPhaseLayerFilter(bp_layers::MOVING);
            let obj_filter = SpecifiedObjectLayerFilter(layers::HQ_DEBRIS);
            let filters: [(&dyn BroadPhaseLayerFilter, &dyn ObjectLayerFilter); 3] = [
                (&NoFilter, &NoFilter),
                (&bp_filter, &NoFilter),
                (&NoFilter, &obj_filter),
            ];
            let (bpf, olf) = filters[(self.rng.next_u64() % 3) as usize];

            let origin = self.random_point();
            let dir = self.random_point();
            let ray = RayCast::new(origin, dir);
            let (mut a, mut b) = (AllHitCollector::new(), AllHitCollector::new());
            self.tree.cast_ray(&ray, &mut a, bpf, olf);
            self.brute.cast_ray(&ray, &mut b, bpf, olf);
            compare_casts(&a.hits, &b.hits, exact);

            let half = Vec3A::new(
                self.rng.range(0.5, 10.0),
                self.rng.range(0.5, 10.0),
                self.rng.range(0.5, 10.0),
            );
            let cast = AABoxCast {
                aabox: AABox::new(origin - half, origin + half),
                direction: dir,
            };
            let (mut a, mut b) = (AllHitCollector::new(), AllHitCollector::new());
            self.tree.cast_aabox(&cast, &mut a, bpf, olf);
            self.brute.cast_aabox(&cast, &mut b, bpf, olf);
            let a: Vec<_> = a
                .hits
                .iter()
                .map(|h| BroadPhaseCastResult {
                    body_id: h.body_id,
                    fraction: h.fraction,
                })
                .collect();
            let b: Vec<_> = b
                .hits
                .iter()
                .map(|h| BroadPhaseCastResult {
                    body_id: h.body_id,
                    fraction: h.fraction,
                })
                .collect();
            compare_casts(&a, &b, exact);

            let radius = self.rng.range(0.0, 15.0);
            let obox = OrientedBox::new(
                Affine3A::from_rotation_translation(self.rng.rotation(), origin.into()),
                half,
            );
            type Query<'a> = Box<dyn Fn(&dyn BroadPhaseQuery, &mut AllHitCollector<BodyId>) + 'a>;
            let queries: [Query; 5] = [
                Box::new(|q, c| q.collide_aabox(&cast.aabox, c, bpf, olf)),
                // Huge boxes also overlap the no-hit bounds of empty slots.
                Box::new(|q, c| q.collide_aabox(&AABox::biggest(), c, bpf, olf)),
                Box::new(|q, c| q.collide_sphere(origin, radius, c, bpf, olf)),
                Box::new(|q, c| q.collide_point(origin, c, bpf, olf)),
                Box::new(|q, c| q.collide_oriented_box(&obox, c, bpf, olf)),
            ];
            for query in &queries {
                let (mut a, mut b) = (AllHitCollector::new(), AllHitCollector::new());
                query(&self.tree, &mut a);
                query(&self.brute, &mut b);
                compare_ids(a.hits, b.hits, exact);
            }
        }

        // Pair finding re-checks real bounds, so it always matches exactly.
        let active = self.bodies.active_bodies().to_vec();
        let (mut a, mut b) = (AllHitCollector::<BodyPair>::new(), AllHitCollector::new());
        self.tree.find_colliding_pairs(
            &self.bodies,
            &active,
            0.02,
            &self.obj_vs_bp,
            &self.pairs,
            &mut a,
        );
        self.brute.find_colliding_pairs(
            &self.bodies,
            &active,
            0.02,
            &self.obj_vs_bp,
            &self.pairs,
            &mut b,
        );
        a.hits.sort();
        b.hits.sort();
        assert_eq!(a.hits, b.hits);
        let mut unordered: Vec<_> = a
            .hits
            .iter()
            .map(|p| (p.body_a.min(p.body_b), p.body_a.max(p.body_b)))
            .collect();
        unordered.sort();
        unordered.dedup();
        assert_eq!(unordered.len(), a.hits.len(), "each pair is reported once");
    }
}

fn compare_ids(mut tree: Vec<BodyId>, mut brute: Vec<BodyId>, exact: bool) {
    tree.sort();
    brute.sort();
    assert!(
        tree.windows(2).all(|w| w[0] != w[1]),
        "a body is reported once"
    );
    if exact {
        assert_eq!(tree, brute);
    } else {
        assert!(
            brute.iter().all(|id| tree.contains(id)),
            "the tree must not miss a body"
        );
    }
}

fn compare_casts(tree: &[BroadPhaseCastResult], brute: &[BroadPhaseCastResult], exact: bool) {
    compare_ids(
        tree.iter().map(|h| h.body_id).collect(),
        brute.iter().map(|h| h.body_id).collect(),
        exact,
    );
    if exact {
        for b in brute {
            let t = tree.iter().find(|t| t.body_id == b.body_id).unwrap();
            assert_eq!(t.fraction, b.fraction);
        }
    }
}

#[test]
fn quad_tree_matches_brute_force_through_random_edits() {
    for seed in 0..4 {
        let mut s = Scene::new(seed);
        s.create_bodies(300);
        s.add_pending(false);
        s.activate_some(80);
        s.compare_queries(true);
        for round in 0..12 {
            s.create_bodies(40);
            s.add_pending(round % 3 == 0);
            s.move_bodies(60);
            s.change_layers(10);
            s.remove_bodies(25);
            s.activate_some(20);
            s.compare_queries(false);
            match round % 4 {
                0 => {
                    s.tree.optimize(&s.bodies);
                    s.compare_queries(true);
                }
                1 => {
                    // Rebuild every tree incrementally (one dirty tree per update).
                    for _ in 0..bp_layers::NUM_LAYERS {
                        let state = s.tree.update_prepare(&s.bodies);
                        s.tree.update_finalize(state);
                    }
                    s.compare_queries(true);
                }
                _ => {}
            }
        }
    }
}

#[test]
fn closest_hit_ray_returns_the_nearest_body_and_any_hit_stops_early() {
    let mut s = Scene::new(7);
    s.create_bodies(200);
    s.add_pending(false);
    for _ in 0..50 {
        let ray = RayCast::new(s.random_point(), s.random_point());
        let mut all = AllHitCollector::new();
        s.brute.cast_ray(&ray, &mut all, &NoFilter, &NoFilter);
        let mut closest = crate::collision::ClosestHitCollector::new();
        s.tree.cast_ray(&ray, &mut closest, &NoFilter, &NoFilter);
        let best = all.hits.iter().map(|h| h.fraction).fold(f32::MAX, f32::min);
        assert_eq!(closest.hit.map_or(f32::MAX, |h| h.fraction), best);

        let mut any = crate::collision::AnyHitCollector::new();
        s.tree
            .collide_sphere(ray.origin, 10.0, &mut any, &NoFilter, &NoFilter);
        let mut all = AllHitCollector::<BodyId>::new();
        s.brute
            .collide_sphere(ray.origin, 10.0, &mut all, &NoFilter, &NoFilter);
        assert_eq!(any.hit.is_some(), all.had_hit());
    }
}

#[test]
fn rebuild_prepared_before_an_edit_is_discarded() {
    let mut s = Scene::new(3);
    s.create_bodies(50);
    s.add_pending(true);
    let state = s.tree.update_prepare(&s.bodies);
    s.remove_bodies(5);
    s.tree.update_finalize(state);
    s.tree.validate(&s.bodies);
    s.compare_queries(false);
    s.tree.optimize(&s.bodies);
    s.compare_queries(true);
}

#[test]
fn nodes_are_recycled_by_rebuilds() {
    let mut s = Scene::new(11);
    s.create_bodies(128);
    let ids = s.pending.clone();
    s.add_pending(true);
    s.tree.optimize(&s.bodies);
    let after_first = s.tree.num_allocated_nodes();
    for _ in 0..10 {
        s.tree.remove_bodies(&ids);
        s.tree.add_bodies(&s.bodies, &ids);
        s.tree.optimize(&s.bodies);
        assert_eq!(s.tree.num_allocated_nodes(), after_first);
    }
    // 128 bodies spread over 6 trees: a handful of nodes per tree.
    assert!(after_first < 128, "{after_first} nodes");
}
