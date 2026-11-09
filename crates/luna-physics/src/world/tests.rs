use std::sync::Arc;

use super::*;
use crate::body::{AllowedDofs, MotionQuality, OverrideMassProperties};
use crate::collision::{AllHitCollector, RayCastSettings};
use crate::layers::tests::{bp_layers, layers, test_layer_setup};
use crate::layers::{
    BroadPhaseLayer, BroadPhaseLayerInterfaceMask, CollisionGroup, GroupFilterTable, NoFilter,
    ObjectLayerPairFilterMask, ObjectVsBroadPhaseLayerFilterMask, SpecifiedBroadPhaseLayerFilter,
};
use crate::math::{Affine3A, Mat3A, PI, Vec3A, to_rvec3};
use crate::query::RRayCast;
use crate::shape::{
    BoxShape, ConvexHullShape, ConvexHullShapeSettings, MassProperties, ShapeRef, SphereShape,
};
use crate::test_util::{assert_approx, assert_vec_approx};

fn test_world(max_bodies: u32) -> PhysicsWorld {
    let (bp, obj_vs_bp, pairs) = test_layer_setup();
    PhysicsWorld::new(max_bodies, bp, obj_vs_bp, pairs)
}

fn box_shape(half: f32) -> ShapeRef {
    Arc::new(BoxShape::new(Vec3A::splat(half), 0.05))
}

/// Box body the way the physics tests make them: no damping, in collision group 0.
fn box_settings(
    position: Vec3A,
    motion: MotionType,
    layer: ObjectLayer,
    half: f32,
) -> BodyCreationSettings {
    let mut s = BodyCreationSettings::new(
        box_shape(half),
        to_rvec3(position),
        Quat::IDENTITY,
        motion,
        layer,
    );
    s.linear_damping = 0.0;
    s.angular_damping = 0.0;
    s.collision_group.group_id = 0;
    s
}

fn create_box(
    w: &mut PhysicsWorld,
    position: Vec3A,
    motion: MotionType,
    layer: ObjectLayer,
    activation: Activation,
) -> BodyId {
    w.create_and_add_body(&box_settings(position, motion, layer, 1.0), activation)
        .unwrap()
}

#[test]
fn bodies_are_found_until_destroyed_and_reused_slots_get_a_new_generation() {
    let mut w = test_world(16);
    assert!(w.body(BodyId::INVALID).is_none());

    let id1 = create_box(
        &mut w,
        Vec3A::ZERO,
        MotionType::Static,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    assert_eq!((id1.index(), id1.generation()), (0, 1));
    let id2 = create_box(
        &mut w,
        Vec3A::ZERO,
        MotionType::Static,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    assert_eq!((id2.index(), id2.generation()), (1, 1));
    assert!(w.body(id1).is_some() && w.is_added(id1));

    w.remove_body(id1);
    assert!(w.body(id1).is_some());
    assert!(!w.is_added(id1));

    w.destroy_body(id1);
    assert!(w.body(id1).is_none());

    let id3 = create_box(
        &mut w,
        Vec3A::ZERO,
        MotionType::Static,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    assert_eq!((id3.index(), id3.generation()), (0, 2));
    assert!(w.is_added(id3));
    assert!(
        w.body(id1).is_none(),
        "the old id must not reach the new body"
    );
    assert_eq!(w.num_bodies(), 2);
}

#[test]
fn generations_keep_increasing_when_a_slot_is_reused() {
    let mut w = test_world(16);
    let id0 = create_box(
        &mut w,
        Vec3A::ZERO,
        MotionType::Dynamic,
        layers::MOVING,
        Activation::DontActivate,
    );
    assert_eq!(id0, BodyId::new(0, 1));
    for generation in 1..258 {
        let id = create_box(
            &mut w,
            Vec3A::ZERO,
            MotionType::Dynamic,
            layers::MOVING,
            Activation::DontActivate,
        );
        assert_eq!(id, BodyId::new(1, generation));
        w.remove_body(id);
        w.destroy_body(id);
    }
}

#[test]
fn bodies_can_be_created_with_chosen_ids() {
    let mut w = test_world(16);
    let bc = box_settings(Vec3A::ZERO, MotionType::Static, layers::NON_MOVING, 1.0);

    let b1 = w.create_body(&bc).unwrap();
    assert_eq!(b1, BodyId::new(0, 1));
    assert!(w.create_body_with_id(BodyId::new(0, 1), &bc).is_none());
    assert!(w.create_body_with_id(BodyId::new(0, 2), &bc).is_none());
    w.destroy_body(b1);

    let b1 = w.create_body_with_id(BodyId::new(0, 10), &bc).unwrap();
    assert_eq!(b1, BodyId::new(0, 10));
    w.destroy_body(b1);

    // Normal creation continues from the chosen generation.
    let b1 = w.create_body(&bc).unwrap();
    assert_eq!(b1, BodyId::new(0, 11));

    // Leaving slot 1 open.
    let b2 = w.create_body_without_id(&bc);
    assert!(!b2.id().is_valid());
    let b2 = w.assign_body_id(b2, Some(BodyId::new(2, 1))).unwrap();
    assert_eq!(b2, BodyId::new(2, 1));

    let b3 = w.create_body(&bc).unwrap();
    assert_eq!(b3, BodyId::new(1, 1), "the open slot is handed out first");
    let b4 = w.create_body(&bc).unwrap();
    assert_eq!(b4, BodyId::new(3, 1));

    assert!(w.create_body_with_id(BodyId::new(3, 1), &bc).is_none());
    w.destroy_body(b4);
    let b4 = w.create_body_with_id(BodyId::new(3, 1), &bc).unwrap();
    assert_eq!(b4, BodyId::new(3, 1));

    let taken = w.unassign_body_id(b1).unwrap();
    assert!(!taken.id().is_valid());
    drop(taken);

    w.destroy_bodies(&[b2, b3, b4]);
    let b1 = w.create_body_with_id(BodyId::new(0, 1), &bc).unwrap();
    assert_eq!(b1, BodyId::new(0, 1));
    w.destroy_body(b1);
    assert_eq!(w.num_bodies(), 0);
}

#[test]
fn planned_ids_go_to_the_next_bodies_created_while_their_slots_are_free() {
    let mut w = test_world(16);
    let bc = box_settings(Vec3A::ZERO, MotionType::Static, layers::NON_MOVING, 1.0);
    let first = w.create_body(&bc).unwrap();
    w.plan_body_ids(&[BodyId::new(5, 3), first, BodyId::new(2, 7)]);
    assert_eq!(w.create_body(&bc), Some(BodyId::new(5, 3)));
    assert_eq!(
        w.create_body(&bc),
        Some(BodyId::new(4, 1)),
        "a taken slot falls back to the next free one"
    );
    assert_eq!(w.create_body(&bc), Some(BodyId::new(2, 7)));
    assert_eq!(
        w.create_body(&bc),
        Some(BodyId::new(3, 1)),
        "the plan ran out"
    );
}

#[test]
fn user_data_comes_from_settings_and_round_trips() {
    let mut w = test_world(4);
    let mut s = box_settings(Vec3A::ZERO, MotionType::Dynamic, layers::MOVING, 1.0);
    s.user_data = 0x1234_5678_8765_4321;
    let id = w.create_body(&s).unwrap();
    assert_eq!(w.user_data(id), 0x1234_5678_8765_4321);
    w.set_user_data(id, 0x5678_1234_4321_8765);
    assert_eq!(w.body(id).unwrap().user_data(), 0x5678_1234_4321_8765);
    assert_eq!(
        w.body(id).unwrap().body_creation_settings().user_data,
        0x5678_1234_4321_8765
    );
}

#[test]
fn body_position_is_the_origin_and_the_center_of_mass_is_offset_by_the_shape() {
    let box_pos = Vec3A::new(1.0, 2.0, 3.0);
    let box_rotation = Quat::from_axis_angle(glam::Vec3::X, 0.25 * PI);
    let corners: Vec<Vec3A> = (0..8)
        .map(|i| {
            let c = Vec3A::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            );
            box_rotation * c + box_pos
        })
        .collect();
    let shape: ShapeRef =
        Arc::new(ConvexHullShape::new(&ConvexHullShapeSettings::new(corners)).unwrap());
    assert_vec_approx(shape.center_of_mass(), box_pos, 1.0e-4);

    let body_pos = Vec3A::new(4.0, 5.0, 6.0);
    let body_rotation = Quat::from_axis_angle(glam::Vec3::Y, 0.3 * PI);
    let body_transform = Affine3A::from_rotation_translation(body_rotation, body_pos.into());
    let com_transform = body_transform * Affine3A::from_translation(box_pos.into());

    let mut w = test_world(4);
    let s = BodyCreationSettings::new(
        shape,
        to_rvec3(body_pos),
        body_rotation,
        MotionType::Static,
        layers::NON_MOVING,
    );
    let id = w.create_body(&s).unwrap();
    let b = w.body(id).unwrap();
    assert_vec_approx(crate::math::to_vec3a(b.position()), body_pos, 1.0e-5);
    assert!(b.rotation().abs_diff_eq(body_rotation, 1.0e-6));
    assert!(b.world_transform().abs_diff_eq(body_transform, 1.0e-5));
    assert_vec_approx(
        crate::math::to_vec3a(b.center_of_mass_position()),
        com_transform.translation,
        1.0e-4,
    );
    assert!(
        b.center_of_mass_transform()
            .abs_diff_eq(com_transform, 1.0e-4)
    );
    assert!(
        b.inverse_center_of_mass_transform()
            .abs_diff_eq(com_transform.inverse(), 1.0e-4)
    );
}

#[test]
fn creating_beyond_max_bodies_fails_until_one_is_destroyed() {
    let mut w = test_world(1);
    let sphere: ShapeRef = Arc::new(SphereShape::new(1.0));
    let s = BodyCreationSettings::new(
        sphere,
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
    );
    let b1 = w.create_body(&s).unwrap();
    assert!(w.create_body(&s).is_none());
    w.destroy_body(b1);
    let b2 = w.create_body(&s).unwrap();
    w.destroy_body(b2);
}

#[test]
fn bodies_added_one_by_one_are_all_found_by_rays_and_pair_finding() {
    const MAX: usize = 128;
    let mut w = test_world(MAX as u32);
    let sphere: ShapeRef = Arc::new(SphereShape::new(1.0));
    let s = BodyCreationSettings::new(
        sphere,
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    w.create_and_add_body(&s, Activation::Activate).unwrap();
    for repeat in 0..10 {
        let ids: Vec<BodyId> = (0..MAX - 1)
            .map(|_| w.create_and_add_body(&s, Activation::Activate).unwrap())
            .collect();
        if repeat < 9 {
            for id in ids {
                w.deactivate_body(id);
                w.remove_body(id);
                w.destroy_body(id);
            }
        }
    }

    let mut rays = AllHitCollector::new();
    w.narrow_phase_query().cast_ray_with_collector(
        &RRayCast::new(
            to_rvec3(Vec3A::new(-2.0, 0.0, 0.0)),
            Vec3A::new(2.0, 0.0, 0.0),
        ),
        &RayCastSettings::default(),
        &mut rays,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &crate::collision::DefaultShapeFilter,
    );
    assert_eq!(rays.hits.len(), MAX);

    let mut pairs = AllHitCollector::new();
    w.find_colliding_pairs(&mut pairs);
    assert_eq!(pairs.hits.len(), MAX * (MAX - 1) / 2);
}

#[test]
fn repeated_batch_add_and_remove_with_optimize_reuses_tree_nodes() {
    const MAX: u32 = 128;
    let mut w = test_world(MAX);
    let sphere: ShapeRef = Arc::new(SphereShape::new(1.0));
    let s = BodyCreationSettings::new(
        sphere,
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        layers::MOVING,
    );
    let bodies: Vec<BodyId> = (0..MAX).map(|_| w.create_body(&s).unwrap()).collect();
    let mut nodes = None;
    for _ in 0..10 {
        let state = w.add_bodies_prepare(&bodies);
        assert!(bodies.iter().all(|&id| !w.is_added(id)));
        w.add_bodies_finalize(state, Activation::DontActivate);
        assert!(bodies.iter().all(|&id| w.is_added(id)));
        w.remove_bodies(&bodies);
        assert!(bodies.iter().all(|&id| !w.is_added(id)));
        w.optimize_broad_phase();
        let n = w.broad_phase().num_allocated_nodes();
        assert_eq!(*nodes.get_or_insert(n), n);
    }
}

#[test]
fn dropping_a_prepared_batch_adds_nothing() {
    let mut w = test_world(8);
    let ids: Vec<BodyId> = (0..4)
        .map(|i| {
            w.create_body(&box_settings(
                Vec3A::splat(i as f32 * 3.0),
                MotionType::Dynamic,
                layers::MOVING,
                1.0,
            ))
            .unwrap()
        })
        .collect();
    drop(w.add_bodies_prepare(&ids));
    assert!(ids.iter().all(|&id| !w.is_added(id)));
    let state = w.add_bodies_prepare(&ids);
    w.add_bodies_finalize(state, Activation::Activate);
    assert!(ids.iter().all(|&id| w.is_added(id) && w.is_active(id)));
    let mut hits = AllHitCollector::new();
    w.broad_phase_query()
        .collide_aabox(&AABox::biggest(), &mut hits, &NoFilter, &NoFilter);
    assert_eq!(hits.hits.len(), 4);
}

#[test]
fn body_creation_settings_round_trip_through_a_body() {
    let mut w = test_world(4);
    let id = create_box(
        &mut w,
        Vec3A::new(0.0, 0.99, 0.0),
        MotionType::Dynamic,
        layers::MOVING,
        Activation::Activate,
    );
    w.deactivate_body(id);
    w.remove_body(id);

    let sphere: ShapeRef = Arc::new(SphereShape::new(1.0));
    let mut bcs = BodyCreationSettings::new(
        sphere,
        to_rvec3(Vec3A::new(1.0, 0.99, 0.0)),
        Quat::from_axis_angle(glam::Vec3::X, 0.1),
        MotionType::Kinematic,
        layers::MOVING,
    );
    bcs.object_layer = layers::MOVING2;
    bcs.collision_group = CollisionGroup::new(Some(Arc::new(GroupFilterTable::new(10))), 1, 2);
    bcs.linear_velocity = Vec3A::new(-0.1, -0.2, -0.3);
    bcs.angular_velocity = Vec3A::new(0.1, 0.2, 0.3);
    bcs.user_data = 1234;
    bcs.allow_dynamic_or_kinematic = true;
    bcs.is_sensor = true;
    bcs.collide_kinematic_vs_non_dynamic = true;
    bcs.use_manifold_reduction = false;
    bcs.apply_gyroscopic_force = true;
    bcs.motion_quality = MotionQuality::LinearCast;
    bcs.enhanced_internal_edge_removal = true;
    bcs.allow_sleeping = false;
    bcs.friction = 0.3;
    bcs.restitution = 0.4;
    bcs.linear_damping = 0.01;
    bcs.angular_damping = 0.02;
    bcs.max_linear_velocity = 100.0;
    bcs.max_angular_velocity = PI * 60.0;
    bcs.gravity_factor = 0.5;
    bcs.num_velocity_steps_override = 1;
    bcs.num_position_steps_override = 3;
    bcs.override_mass_properties = OverrideMassProperties::MassAndInertiaProvided;
    bcs.mass_properties_override = MassProperties {
        mass: 4.0,
        inertia: Mat3A::from_diagonal(glam::Vec3::splat(8.0)),
    };
    w.apply_body_creation_settings(id, &bcs);
    assert!(w.body(id).unwrap().body_creation_settings() == bcs);
    assert_eq!(w.body(id).unwrap().broad_phase_layer(), bp_layers::MOVING2);

    w.add_body(id, Activation::Activate);
    assert!(w.is_added(id) && w.is_active(id));
}

#[test]
fn static_body_settings_report_no_motion() {
    let mut w = test_world(4);
    let id = create_box(
        &mut w,
        Vec3A::ZERO,
        MotionType::Static,
        layers::NON_MOVING,
        Activation::Activate,
    );
    assert!(!w.is_active(id), "static bodies never activate");
    let s = w.body(id).unwrap().body_creation_settings();
    assert!(!s.allow_dynamic_or_kinematic);
    assert_eq!(s.mass_properties_override.mass, f32::MAX);
    assert_eq!(s.allowed_dofs, AllowedDofs::ALL);
}

#[test]
fn active_list_tracks_activation_and_swap_removes() {
    let mut w = test_world(8);
    let ids: Vec<BodyId> = (0..4)
        .map(|i| {
            create_box(
                &mut w,
                Vec3A::splat(i as f32 * 3.0),
                MotionType::Dynamic,
                layers::MOVING,
                Activation::Activate,
            )
        })
        .collect();
    assert_eq!(w.active_bodies(), &ids[..]);

    w.body_mut(ids[0])
        .unwrap()
        .motion_properties_mut()
        .unwrap()
        .set_linear_velocity(Vec3A::X);
    w.deactivate_body(ids[0]);
    assert!(!w.is_active(ids[0]));
    assert_eq!(
        w.body(ids[0]).unwrap().linear_velocity(),
        Vec3A::ZERO,
        "sleeping zeroes velocity"
    );
    assert_eq!(w.active_bodies(), &[ids[3], ids[1], ids[2]]);
    for (i, &id) in w.active_bodies().iter().enumerate() {
        assert_eq!(w.body(id).unwrap().index_in_active_bodies(), i as u32);
    }

    w.activate_body(ids[0]);
    w.activate_body(ids[0]);
    assert_eq!(w.active_bodies().len(), 4);

    w.remove_body(ids[1]);
    assert!(!w.is_active(ids[1]), "removing deactivates");
    w.activate_body(ids[1]);
    assert!(
        !w.is_active(ids[1]),
        "bodies outside the broadphase stay asleep"
    );

    w.set_motion_type(ids[2], MotionType::Static, Activation::Activate);
    assert!(!w.is_active(ids[2]));
    w.set_motion_type(ids[2], MotionType::Kinematic, Activation::Activate);
    assert!(w.is_active(ids[2]) && w.body(ids[2]).unwrap().is_kinematic());

    w.deactivate_bodies(&ids);
    assert!(w.active_bodies().is_empty());
    w.activate_bodies_in_aabox(
        &AABox::new(Vec3A::splat(-1.5), Vec3A::splat(6.5)),
        &NoFilter,
        &NoFilter,
    );
    let mut active = w.active_bodies().to_vec();
    active.sort();
    assert_eq!(active, vec![ids[0], ids[2]]);
}

#[test]
#[should_panic(expected = "allow_dynamic_or_kinematic")]
fn static_body_without_motion_properties_cannot_become_dynamic() {
    let mut w = test_world(4);
    let id = create_box(
        &mut w,
        Vec3A::ZERO,
        MotionType::Static,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    w.set_motion_type(id, MotionType::Dynamic, Activation::Activate);
}

#[test]
fn moving_a_body_updates_its_bounds_and_queries_and_wakes_it_on_request() {
    let mut w = test_world(4);
    let id = create_box(
        &mut w,
        Vec3A::ZERO,
        MotionType::Dynamic,
        layers::MOVING,
        Activation::DontActivate,
    );
    w.set_position_and_rotation(
        id,
        to_rvec3(Vec3A::new(10.0, 0.0, 0.0)),
        Quat::IDENTITY,
        Activation::DontActivate,
    );
    assert!(!w.is_active(id));
    assert_vec_approx(
        w.body(id).unwrap().world_space_bounds().center(),
        Vec3A::new(10.0, 0.0, 0.0),
        1.0e-6,
    );
    w.update_broad_phase();
    let mut hits = AllHitCollector::new();
    w.broad_phase_query()
        .collide_point(Vec3A::ZERO, &mut hits, &NoFilter, &NoFilter);
    assert!(hits.hits.is_empty(), "the rebuilt tree is tight again");
    w.broad_phase_query().collide_point(
        Vec3A::new(10.0, 0.0, 0.0),
        &mut hits,
        &NoFilter,
        &NoFilter,
    );
    assert_eq!(hits.hits, vec![id]);

    w.set_rotation(id, Quat::from_rotation_z(0.25 * PI), Activation::Activate);
    assert!(w.is_active(id));
    let half_diagonal = 2.0f32.sqrt();
    assert_approx(
        w.body(id).unwrap().world_space_bounds().max.x,
        10.0 + half_diagonal,
        1.0e-5,
    );
    w.set_position(id, RVec3::ZERO, Activation::DontActivate);
    assert_eq!(w.body(id).unwrap().position(), RVec3::ZERO);

    let before = w.body(id).unwrap().world_space_bounds().min;
    w.set_position_and_rotation_when_changed(
        id,
        RVec3::ZERO,
        w.body(id).unwrap().rotation(),
        Activation::DontActivate,
    );
    assert_eq!(w.body(id).unwrap().world_space_bounds().min, before);
}

#[test]
fn object_layer_changes_move_bodies_between_broad_phase_trees() {
    let mut w = test_world(16);
    let moving = create_box(
        &mut w,
        Vec3A::new(0.0, 1.0, 0.0),
        MotionType::Dynamic,
        layers::MOVING,
        Activation::Activate,
    );
    let hq = create_box(
        &mut w,
        Vec3A::new(0.0, 3.0, 0.0),
        MotionType::Dynamic,
        layers::HQ_DEBRIS,
        Activation::Activate,
    );
    let lq = create_box(
        &mut w,
        Vec3A::new(0.0, 5.0, 0.0),
        MotionType::Dynamic,
        layers::LQ_DEBRIS,
        Activation::Activate,
    );
    let bp_of = |w: &PhysicsWorld, id| w.body(id).unwrap().broad_phase_layer();
    assert_eq!(bp_of(&w, moving), bp_layers::MOVING);
    assert_eq!(bp_of(&w, hq), bp_layers::MOVING);
    assert_eq!(bp_of(&w, lq), bp_layers::LQ_DEBRIS);

    let in_tree = |w: &PhysicsWorld, layer: BroadPhaseLayer| {
        let mut hits = AllHitCollector::new();
        w.broad_phase_query().collide_aabox(
            &AABox::biggest(),
            &mut hits,
            &SpecifiedBroadPhaseLayerFilter(layer),
            &NoFilter,
        );
        hits.hits.sort();
        hits.hits
    };
    assert_eq!(in_tree(&w, bp_layers::MOVING), vec![moving, hq]);

    w.set_object_layer(hq, layers::LQ_DEBRIS);
    assert_eq!(w.body(hq).unwrap().object_layer(), layers::LQ_DEBRIS);
    assert_eq!(bp_of(&w, hq), bp_layers::LQ_DEBRIS);
    assert_eq!(in_tree(&w, bp_layers::MOVING), vec![moving]);
    assert_eq!(in_tree(&w, bp_layers::LQ_DEBRIS), vec![hq, lq]);

    // Same broadphase layer: the body stays in its tree but queries see the new object layer.
    w.set_object_layer(moving, layers::HQ_DEBRIS);
    assert_eq!(bp_of(&w, moving), bp_layers::MOVING);
    let mut hits = AllHitCollector::new();
    w.broad_phase_query().collide_aabox(
        &AABox::biggest(),
        &mut hits,
        &NoFilter,
        &crate::layers::SpecifiedObjectLayerFilter(layers::HQ_DEBRIS),
    );
    assert_eq!(hits.hits, vec![moving]);
}

#[test]
fn pair_finding_follows_mask_layers() {
    const STATIC: u32 = 1;
    const FLOOR1: u32 = 2;
    const FLOOR2: u32 = 4;
    const FLOOR3: u32 = 8;
    const ALL: u32 = STATIC | FLOOR1 | FLOOR2 | FLOOR3;
    let mut bp = BroadPhaseLayerInterfaceMask::new(2);
    bp.configure_layer(BroadPhaseLayer(0), STATIC, 0);
    bp.configure_layer(BroadPhaseLayer(1), FLOOR1 | FLOOR2 | FLOOR3, 0);
    let obj_vs_bp = ObjectVsBroadPhaseLayerFilterMask::new(&bp);
    let mut w = PhysicsWorld::new(16, bp, obj_vs_bp, ObjectLayerPairFilterMask);
    let layer = ObjectLayerPairFilterMask::object_layer;

    let floor = |w: &mut PhysicsWorld, y: f32, mask: u32| {
        let mut s = BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::new(10.0, 0.1, 10.0), 0.05)),
            to_rvec3(Vec3A::new(0.0, y, 0.0)),
            Quat::IDENTITY,
            MotionType::Static,
            layer(STATIC, mask),
        );
        s.user_data = mask as u64;
        w.create_and_add_body(&s, Activation::DontActivate).unwrap()
    };
    let floor1 = floor(&mut w, 0.0, FLOOR1);
    let floor2 = floor(&mut w, 0.0, FLOOR2);
    let floor3 = floor(&mut w, 0.0, FLOOR3);
    // Dynamic boxes overlapping all three floors, each only colliding with its own floor.
    let dynamic = |w: &mut PhysicsWorld, group: u32| {
        let mut s = box_settings(Vec3A::ZERO, MotionType::Dynamic, layer(group, ALL), 0.5);
        s.collision_group = CollisionGroup::default();
        w.create_and_add_body(&s, Activation::Activate).unwrap()
    };
    let d1 = dynamic(&mut w, FLOOR1);
    let d2 = dynamic(&mut w, FLOOR2);
    let d3 = dynamic(&mut w, FLOOR3);
    assert_eq!(
        w.body(floor1).unwrap().broad_phase_layer(),
        BroadPhaseLayer(0)
    );
    assert_eq!(w.body(d1).unwrap().broad_phase_layer(), BroadPhaseLayer(1));

    let mut pairs = AllHitCollector::new();
    w.find_colliding_pairs(&mut pairs);
    let mut found: Vec<_> = pairs.hits.iter().map(|p| (p.body_a, p.body_b)).collect();
    found.sort();
    // Dynamic boxes collide with their own floor and (all bits in their mask) with each other.
    let mut expected = vec![
        (d1, floor1),
        (d2, floor2),
        (d3, floor3),
        (d1, d2),
        (d1, d3),
        (d2, d3),
    ];
    expected.sort();
    assert_eq!(found, expected);
}

#[test]
fn collision_groups_and_motion_types_gate_pairs() {
    let mut w = test_world(16);
    let filter: Arc<dyn crate::layers::GroupFilter> = Arc::new(GroupFilterTable::new(2));
    let mut make = |motion, sub_group: u32, sensor: bool| {
        let mut s = box_settings(Vec3A::ZERO, motion, layers::MOVING, 1.0);
        s.collision_group = CollisionGroup::new(Some(filter.clone()), 7, sub_group);
        s.is_sensor = sensor;
        w.create_and_add_body(&s, Activation::Activate).unwrap()
    };
    let a = make(MotionType::Dynamic, 0, false);
    let b = make(MotionType::Dynamic, 0, false);
    let k1 = make(MotionType::Kinematic, 1, false);
    let k2 = make(MotionType::Kinematic, 1, true);
    let mut pairs = AllHitCollector::new();
    w.find_colliding_pairs(&mut pairs);
    let mut found: Vec<_> = pairs
        .hits
        .iter()
        .map(|p| (p.body_a.min(p.body_b), p.body_a.max(p.body_b)))
        .collect();
    found.sort();
    // a-b share a sub group; k1-k2 too (kinematic vs sensor would otherwise collide).
    assert_eq!(found, vec![(a, k1), (a, k2), (b, k1), (b, k2)]);
}

#[test]
fn set_shape_keeps_the_origin_and_updates_bounds_and_mass() {
    let mut w = test_world(16);
    let id = create_box(
        &mut w,
        Vec3A::new(0.0, 5.0, 0.0),
        MotionType::Dynamic,
        layers::MOVING,
        Activation::DontActivate,
    );
    // A sphere shifted up by 1: the center of mass moves with it, the origin stays.
    let sphere: ShapeRef = Arc::new(SphereShape::new(0.5));
    let shifted: ShapeRef = Arc::new(crate::shape::RotatedTranslatedShape::new(
        Vec3A::new(0.0, 1.0, 0.0),
        Quat::IDENTITY,
        sphere.clone(),
    ));
    w.set_shape(id, shifted.clone(), true, Activation::Activate);
    let body = w.body(id).unwrap();
    assert!(Arc::ptr_eq(body.shape(), &shifted));
    assert_vec_approx(
        crate::math::to_vec3a(body.position()),
        Vec3A::new(0.0, 5.0, 0.0),
        1.0e-6,
    );
    assert_vec_approx(
        crate::math::to_vec3a(body.center_of_mass_position()),
        Vec3A::new(0.0, 6.0, 0.0),
        1.0e-6,
    );
    assert_vec_approx(
        body.world_space_bounds().min,
        Vec3A::new(-0.5, 5.5, -0.5),
        1.0e-5,
    );
    let mass = 1.0 / body.motion_properties().unwrap().inverse_mass();
    assert_approx(mass, sphere.mass_properties().mass, 1.0e-3);
    assert!(w.is_active(id));
    // The broadphase sees the new bounds.
    let mut hits = AllHitCollector::new();
    w.broad_phase_query()
        .collide_point(Vec3A::new(0.0, 6.4, 0.0), &mut hits, &NoFilter, &NoFilter);
    assert_eq!(hits.hits, vec![id]);
}
