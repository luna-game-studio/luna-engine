//! Soft body tests: the reference engine's soft body tests, acceptance scenes, cross-checks
//! against the reference engine, queries, grouping invariants and determinism across thread
//! counts.

use std::sync::Arc;

use super::*;
use crate::body::OverrideMassProperties;
use crate::layers::tests::layers;
use crate::math::{PI, Vec3, to_vec3a};
use crate::shape::BoxShape;
use crate::step::tests::Ctx;
use crate::test_util::{assert_approx, assert_vec_approx};

mod acceptance;
mod collision;
mod queries;
mod scenes;

/// A cloth in the XZ plane with faces pointing up, like the reference tests build it.
fn create_cloth(
    num_x: u32,
    num_z: u32,
    spacing: f32,
    inv_mass: impl Fn(u32, u32) -> f32,
    attributes: VertexAttributes,
    bend: BendType,
) -> SoftBodySharedSettings {
    let mut s = SoftBodySharedSettings::new();
    let offset = Vec3::new(
        -0.5 * spacing * (num_x - 1) as f32,
        0.0,
        -0.5 * spacing * (num_z - 1) as f32,
    );
    for z in 0..num_z {
        for x in 0..num_x {
            let p = offset + spacing * Vec3::new(x as f32, 0.0, z as f32);
            s.vertices.push(Vertex::new(p, inv_mass(x, z)));
        }
    }
    let index = |x: u32, z: u32| x + z * num_x;
    for z in 0..num_z - 1 {
        for x in 0..num_x - 1 {
            s.add_face(Face::new(index(x, z), index(x, z + 1), index(x + 1, z)));
            s.add_face(Face::new(
                index(x + 1, z),
                index(x, z + 1),
                index(x + 1, z + 1),
            ));
        }
    }
    s.create_constraints(&[attributes], bend, DEFAULT_ANGLE_TOLERANCE);
    s
}

/// An L shaped chain of rods with the first vertex fixed; the last rod points backwards.
fn create_rod_chain() -> SoftBodySharedSettings {
    let mut s = SoftBodySharedSettings::new();
    for (i, p) in [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::new(0.0, -2.0, 0.0),
        Vec3::new(1.0, -2.0, 0.0),
        Vec3::new(2.0, -2.0, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        s.vertices
            .push(Vertex::new(p, if i == 0 { 0.0 } else { 1.0 }));
    }
    s.rod_stretch_shear_constraints = [(0, 1), (1, 2), (2, 3), (4, 3)]
        .map(|(a, b)| RodStretchShear::new(a, b, 0.0))
        .to_vec();
    s.rod_bend_twist_constraints = [(0, 1), (1, 2), (2, 3)]
        .map(|(a, b)| RodBendTwist::new(a, b, 0.0))
        .to_vec();
    s.calculate_rod_properties();
    s
}

/// A cloth with every constraint type: kinematic first row, LRAs, dihedral bends, a volume,
/// skinned last row and rods along the second row.
fn create_settings_with_all_constraint_types() -> SoftBodySharedSettings {
    const NX: u32 = 6;
    const NZ: u32 = 6;
    let mut attributes = VertexAttributes::new(1.0e-4, 1.0e-4, 1.0e-3, LraType::EuclideanDistance);
    attributes.lra_max_distance_multiplier = 1.1;
    let mut s = create_cloth(
        NX,
        NZ,
        0.2,
        |_, z| if z == 0 { 0.0 } else { 1.0 },
        attributes,
        BendType::Dihedral,
    );
    s.volume_constraints
        .push(Volume::new([1, 2, NX + 1, 2 * NX + 1], 1.0e-4));
    s.calculate_volume_constraint_volumes();
    s.inv_bind_matrices.push(InvBind {
        joint_index: 0,
        inv_bind: glam::Mat4::IDENTITY,
    });
    for x in 0..NX {
        let mut skinned = Skinned::new(x + (NZ - 1) * NX, 0.1, 0.05, 10.0);
        skinned.weights[0] = SkinWeight {
            inv_bind_index: 0,
            weight: 1.0,
        };
        s.skinned_constraints.push(skinned);
    }
    s.calculate_skinned_constraint_normals();
    for x in 0..NX - 1 {
        s.rod_stretch_shear_constraints
            .push(RodStretchShear::new(x + NX, x + 1 + NX, 1.0e-4));
        if x > 0 {
            s.rod_bend_twist_constraints
                .push(RodBendTwist::new(x - 1, x, 1.0e-3));
        }
    }
    s.calculate_rod_properties();
    s.optimize();
    s
}

fn add_soft_body(c: &mut Ctx, s: &SoftBodyCreationSettings) -> BodyId {
    c.w.create_and_add_soft_body(s, Activation::Activate)
        .unwrap()
}

fn soft(c: &Ctx, id: BodyId) -> &SoftBodyMotionProperties {
    c.body(id).soft_body().unwrap()
}

/// World position of vertex `i`.
fn vertex_position(c: &Ctx, id: BodyId, i: usize) -> Vec3A {
    let body = c.body(id);
    to_vec3a(body.center_of_mass_position())
        + body.rotation() * body.soft_body().unwrap().vertex(i).position
}

#[test]
fn bend_constraint_returns_a_perturbed_vertex_to_its_rest_angle() {
    let x3_values = [
        Vec3::new(0.0, 0.0, 1.0),   // flat
        Vec3::new(0.0, 0.0, -1.0),  // folded onto the other triangle
        Vec3::new(0.0, 1.0, 0.0),   // 90 degrees concave
        Vec3::new(0.0, -1.0, 0.0),  // 90 degrees convex
        Vec3::new(0.0, 1.0, 1.0),   // 45 degrees concave
        Vec3::new(0.0, -1.0, -1.0), // 135 degrees convex
    ];
    for x3 in x3_values {
        let mut c = Ctx::default();
        let mut s = SoftBodySharedSettings::new();
        s.vertices.push(Vertex::new(Vec3::new(-1.0, 0.0, 0.0), 0.0));
        s.vertices.push(Vertex::new(Vec3::new(1.0, 0.0, 0.0), 0.0));
        s.vertices.push(Vertex::new(Vec3::new(0.0, 0.0, -1.0), 0.0));
        s.vertices.push(Vertex::new(x3, 1.0));
        s.add_face(Face::new(0, 1, 2));
        s.add_face(Face::new(0, 3, 1));
        let attributes = VertexAttributes {
            shear_compliance: f32::MAX,
            bend_compliance: 0.0,
            ..Default::default()
        };
        s.create_constraints(&[attributes], BendType::Dihedral, DEFAULT_ANGLE_TOLERANCE);
        s.optimize();

        let mut sb =
            SoftBodyCreationSettings::new(Arc::new(s), RVec3::ZERO, Quat::IDENTITY, layers::MOVING);
        sb.gravity_factor = 0.0;
        sb.allow_sleeping = false;
        sb.update_position = false;
        let id = add_soft_body(&mut c, &sb);

        // Two configurations per dot product value: test for singularities.
        for angle in [0.0f32, 90.0, 180.0, 270.0] {
            let perturbed = 0.5 * (Quat::from_rotation_x(angle.to_radians()) * Vec3A::from(x3));
            c.body_mut(id)
                .soft_body_mut()
                .unwrap()
                .vertex_mut(3)
                .position = perturbed;
            c.simulate(0.25);
            assert_vec_approx(soft(&c, id).vertex(3).position, Vec3A::from(x3), 1.0e-3);
        }
    }
}

#[test]
fn a_force_moves_a_soft_body_like_a_rigid_body_of_the_same_mass() {
    let mut c = Ctx::default();
    let mut sb = SoftBodyCreationSettings::new(
        Arc::new(SoftBodySharedSettings::create_cube(6, 0.2)),
        RVec3::ZERO,
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.gravity_factor = 0.0;
    sb.linear_damping = 0.0;
    let sb_id = add_soft_body(&mut c, &sb);
    const MASS: f32 = 216.0; // 6 x 6 x 6 vertices of 1 kg
    let inv_mass = c.body(sb_id).motion_properties().unwrap().inverse_mass();
    assert_approx(inv_mass, 1.0 / MASS, 1.0e-6);

    let rb_start = Vec3A::new(0.0, 2.0, 0.0);
    let mut rb = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
        to_rvec3(rb_start),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    rb.gravity_factor = 0.0;
    rb.linear_damping = 0.0;
    rb.override_mass_properties = OverrideMassProperties::CalculateInertia;
    rb.mass_properties_override.mass = MASS;
    let rb_id = c.create_body(&rb, Activation::Activate);

    const STEPS: u32 = 180;
    let force = Vec3A::new(10000.0, 0.0, 0.0);
    for _ in 0..STEPS {
        c.w.add_force(sb_id, force, Activation::Activate);
        c.w.add_force(rb_id, force, Activation::Activate);
        c.simulate_single_step();
    }

    let total_time = STEPS as f32 * c.step_dt();
    let acceleration = force / MASS;
    let expected = c.predict_position(rb_start, Vec3A::ZERO, acceleration, total_time);
    assert_vec_approx(c.position(rb_id), expected, 1.0e-4 * expected.length());
    assert_vec_approx(c.velocity(rb_id), acceleration * total_time, 1.0e-3);
    assert_vec_approx(c.body(rb_id).angular_velocity(), Vec3A::ZERO, 1.0e-6);

    // The soft body gets within 1% of that.
    let expected_soft = expected - rb_start;
    assert_vec_approx(
        c.position(sb_id),
        expected_soft,
        0.01 * expected_soft.length(),
    );
    assert_vec_approx(c.velocity(sb_id), acceleration * total_time, 2.0e-3);
    assert_vec_approx(c.body(sb_id).angular_velocity(), Vec3A::ZERO, 0.01);
}

/// Hangs a cloth by its first row for 2 s; returns the largest top to bottom row distance.
fn hang_cloth(settings: Arc<SoftBodySharedSettings>, num_x: u32, num_z: u32) -> f32 {
    let mut c = Ctx::default();
    let mut sb = SoftBodyCreationSettings::new(
        settings.clone(),
        RVec3::ZERO,
        Quat::from_rotation_x(0.5 * PI),
        layers::MOVING,
    );
    sb.allow_sleeping = false;
    let id = add_soft_body(&mut c, &sb);
    c.simulate(2.0);
    for lra in &settings.lra_constraints {
        let d = vertex_position(&c, id, lra.vertex[1] as usize)
            - vertex_position(&c, id, lra.vertex[0] as usize);
        assert!(d.length() <= lra.max_distance * 1.001);
    }
    (0..num_x)
        .map(|x| {
            let top = vertex_position(&c, id, x as usize);
            let bottom = vertex_position(&c, id, (x + (num_z - 1) * num_x) as usize);
            (bottom - top).length()
        })
        .fold(0.0, f32::max)
}

#[test]
fn long_range_attachments_stop_a_stretchy_cloth_from_stretching() {
    const NX: u32 = 5;
    const NZ: u32 = 10;
    const SPACING: f32 = 0.1;
    let inv_mass = |_, z| if z == 0 { 0.0 } else { 1.0 };
    let rest_length = SPACING * (NZ - 1) as f32;

    let mut no_lra = create_cloth(
        NX,
        NZ,
        SPACING,
        inv_mass,
        VertexAttributes::new(1.0e-2, 1.0e-2, f32::MAX, LraType::None),
        BendType::None,
    );
    assert!(no_lra.lra_constraints.is_empty());
    no_lra.optimize();
    assert!(hang_cloth(Arc::new(no_lra), NX, NZ) > 1.5 * rest_length);

    for lra_type in [LraType::EuclideanDistance, LraType::GeodesicDistance] {
        let mut s = create_cloth(
            NX,
            NZ,
            SPACING,
            inv_mass,
            VertexAttributes::new(1.0e-2, 1.0e-2, f32::MAX, lra_type),
            BendType::None,
        );
        // Every dynamic vertex hangs from the kinematic vertex above it.
        assert_eq!(s.lra_constraints.len(), (NX * (NZ - 1)) as usize);
        for lra in &s.lra_constraints {
            assert_eq!(s.vertices[lra.vertex[0] as usize].inv_mass, 0.0);
            assert!(s.vertices[lra.vertex[1] as usize].inv_mass > 0.0);
            assert_eq!(lra.vertex[0], lra.vertex[1] % NX);
            let expected = SPACING * (lra.vertex[1] / NX) as f32;
            assert_approx(lra.max_distance, expected, 1.0e-5);
        }
        s.calculate_lra_lengths(1.1);
        for lra in &s.lra_constraints {
            let expected = 1.1 * SPACING * (lra.vertex[1] / NX) as f32;
            assert_approx(lra.max_distance, expected, 1.0e-5);
        }
        s.calculate_lra_lengths(1.0);
        s.optimize();
        assert!(hang_cloth(Arc::new(s), NX, NZ) <= rest_length * 1.001);
    }
}

#[test]
fn cosserat_rods_get_frames_along_the_rods_and_keep_a_chain_in_shape() {
    let mut s = create_rod_chain();
    let rods = s.rod_stretch_shear_constraints.clone();
    // The last rod was flipped to follow the one before it.
    assert_eq!(rods[3].vertex, [3, 4]);
    for r in &rods {
        assert_approx(r.length, 1.0, 1.0e-6);
        let [a, b] = r.vertex.map(|v| s.vertices[v as usize]);
        assert_eq!(r.inv_mass, a.inv_mass.min(b.inv_mass));
        let tangent = Vec3A::from(b.position - a.position).normalize();
        assert!(r.bishop.is_normalized());
        assert_vec_approx(r.bishop * Vec3A::Z, tangent, 1.0e-5);
    }
    // Aligned rods share a frame; at the bend the frame turns around the bend axis.
    assert!(rods[0].bishop.abs_diff_eq(rods[1].bishop, 1.0e-5));
    assert_vec_approx(
        rods[1].bishop.conjugate() * Vec3A::Z,
        rods[2].bishop.conjugate() * Vec3A::Z,
        1.0e-5,
    );
    for bt in &s.rod_bend_twist_constraints {
        let expected = (rods[bt.rod[0] as usize].bishop.conjugate()
            * rods[bt.rod[1] as usize].bishop)
            .normalize();
        assert!(bt.omega0.abs_diff_eq(expected, 1.0e-5));
    }
    s.optimize();

    let mut c = Ctx::default();
    let settings = Arc::new(s);
    let mut sb = SoftBodyCreationSettings::new(
        settings.clone(),
        RVec3::ZERO,
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.allow_sleeping = false;
    sb.num_iterations = 20;
    let id = add_soft_body(&mut c, &sb);
    let rods = &settings.rod_stretch_shear_constraints;
    for (r, rod) in rods.iter().enumerate() {
        assert!(soft(&c, id).rod_rotation(r).abs_diff_eq(rod.bishop, 1.0e-6));
        assert_eq!(soft(&c, id).rod_angular_velocity(r), Vec3A::ZERO);
    }

    c.simulate(2.0);

    // The bend twist constraints keep the chain from drooping.
    assert_vec_approx(vertex_position(&c, id, 4), Vec3A::new(2.0, -2.0, 0.0), 0.1);
    let mp = soft(&c, id);
    for (r, rod) in rods.iter().enumerate() {
        let delta =
            mp.vertex(rod.vertex[1] as usize).position - mp.vertex(rod.vertex[0] as usize).position;
        assert_approx(delta.length(), 1.0, 1.0e-2);
        assert!((mp.rod_rotation(r) * Vec3A::Z).dot(delta.normalize()) > 0.99);
    }
    let distance = |a: usize, b: usize| (mp.vertex(a).position - mp.vertex(b).position).length();
    assert_approx(distance(3, 1), 2.0f32.sqrt(), 0.1);
    assert_approx(distance(4, 2), 2.0, 0.1);
}

#[test]
fn pressure_inflates_a_soft_body() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let mut cube = SoftBodySharedSettings::create_cube(5, 0.25);
    cube.volume_constraints.clear();
    for e in &mut cube.edge_constraints {
        e.compliance = 1.0e-4;
    }
    cube.optimize();
    let cube = Arc::new(cube);
    let ids: Vec<BodyId> = (0..2)
        .map(|i| {
            let mut sb = SoftBodyCreationSettings::new(
                cube.clone(),
                to_rvec3(Vec3A::new(i as f32 * 3.0, 0.0, 0.0)),
                Quat::IDENTITY,
                layers::MOVING,
            );
            sb.allow_sleeping = false;
            sb.pressure = if i == 0 { 0.0 } else { 1000.0 };
            let id = add_soft_body(&mut c, &sb);
            assert_approx(soft(&c, id).volume(), 1.0, 1.0e-5);
            id
        })
        .collect();
    c.simulate(1.0);
    assert_approx(soft(&c, ids[0]).volume(), 1.0, 1.0e-3);
    assert!(soft(&c, ids[1]).volume() > 1.05);
}

#[test]
fn shared_settings_survive_clone_and_binary_save_restore() {
    let s = create_settings_with_all_constraint_types();
    assert!(!s.edge_constraints.is_empty());
    assert!(!s.dihedral_bend_constraints.is_empty());
    assert!(!s.volume_constraints.is_empty());
    assert!(!s.skinned_constraints.is_empty());
    assert!(!s.lra_constraints.is_empty());
    assert!(!s.rod_stretch_shear_constraints.is_empty());
    assert!(!s.rod_bend_twist_constraints.is_empty());

    let check_equal = |a: &SoftBodySharedSettings, b: &SoftBodySharedSettings| {
        assert_eq!(a.vertices, b.vertices);
        assert_eq!(a.faces, b.faces);
        assert_eq!(a.edge_constraints, b.edge_constraints);
        assert_eq!(a.dihedral_bend_constraints, b.dihedral_bend_constraints);
        assert_eq!(a.volume_constraints, b.volume_constraints);
        assert_eq!(a.skinned_constraints, b.skinned_constraints);
        assert_eq!(a.inv_bind_matrices, b.inv_bind_matrices);
        assert_eq!(a.lra_constraints, b.lra_constraints);
        assert_eq!(
            a.rod_stretch_shear_constraints,
            b.rod_stretch_shear_constraints
        );
        assert_eq!(a.rod_bend_twist_constraints, b.rod_bend_twist_constraints);
        assert_eq!(a.materials.len(), b.materials.len());
    };
    check_equal(&s, &s.clone());

    let data = s.save_binary_state();
    let restored = SoftBodySharedSettings::restore_binary_state(&data).unwrap();
    check_equal(&s, &restored);
    // Cut off data is rejected.
    assert!(SoftBodySharedSettings::restore_binary_state(&data[..data.len() - 1]).is_none());

    // Both simulate the same, which also covers the grouping that is not public.
    let positions: Vec<Vec<Vec3A>> = [s, restored]
        .into_iter()
        .map(|settings| {
            let mut c = Ctx::default();
            let mut sb = SoftBodyCreationSettings::new(
                Arc::new(settings),
                RVec3::ZERO,
                Quat::IDENTITY,
                layers::MOVING,
            );
            sb.allow_sleeping = false;
            let id = add_soft_body(&mut c, &sb);
            c.simulate(0.5);
            soft(&c, id).vertices().iter().map(|v| v.position).collect()
        })
        .collect();
    assert!(positions[0].iter().all(|p| p.is_finite()));
    assert_eq!(positions[0], positions[1]);
}

#[test]
fn custom_update_moves_a_soft_body_that_is_not_in_the_world() {
    let mut c = Ctx::default();
    let mut sb = SoftBodyCreationSettings::new(
        Arc::new(SoftBodySharedSettings::create_cube(4, 0.25)),
        RVec3::ZERO,
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.linear_damping = 0.0;
    let id = c.w.create_soft_body(&sb).unwrap();
    assert!(!c.w.is_added(id));

    const STEPS: u32 = 60;
    for _ in 0..STEPS {
        c.w.soft_body_custom_update(id, c.dt);
    }
    let total_time = STEPS as f32 * c.dt;
    let gravity = c.w.gravity();
    let expected = c.predict_position(Vec3A::ZERO, Vec3A::ZERO, gravity, total_time);
    assert_vec_approx(c.position(id), expected, 0.05 * expected.length());
    assert_vec_approx(
        c.velocity(id),
        gravity * total_time,
        0.05 * 9.81 * total_time,
    );
    c.w.destroy_body(id);
}

#[test]
fn a_restored_soft_body_state_simulates_the_same_again() {
    use crate::state::{StateRecorder, StateRecorderState};
    let mut c = Ctx::default();
    let mut chain = create_rod_chain();
    chain.optimize();
    let bodies: Vec<BodyId> = [create_settings_with_all_constraint_types(), chain]
        .into_iter()
        .enumerate()
        .map(|(i, settings)| {
            let mut sb = SoftBodyCreationSettings::new(
                Arc::new(settings),
                RVec3::new(5.0 * i as crate::math::Real, 0.0, 0.0),
                Quat::IDENTITY,
                layers::MOVING,
            );
            sb.allow_sleeping = false;
            add_soft_body(&mut c, &sb)
        })
        .collect();
    // The first body is skinned to a joint that rises every step (hard skinned at first).
    let skin = |c: &mut Ctx, step: u32| {
        let joint = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.01 * step as f32, 0.0));
        c.w.skin_soft_body_vertices(bodies[0], &[joint], step == 0);
    };
    skin(&mut c, 0);
    for i in 0..10 {
        skin(&mut c, i);
        c.simulate_single_step();
    }
    let mut state = StateRecorder::new();
    c.w.save_state(&mut state, StateRecorderState::ALL, None);

    let simulate_and_record = |c: &mut Ctx| {
        for i in 10..30 {
            skin(c, i);
            c.simulate_single_step();
        }
        let mut result = Vec::new();
        for &id in &bodies {
            let mp = soft(c, id);
            for v in mp.vertices() {
                result.extend([v.position, v.velocity]);
            }
            for r in 0..mp.settings().rod_stretch_shear_constraints.len() {
                result.extend([
                    Vec3A::from(mp.rod_rotation(r).xyz()),
                    mp.rod_angular_velocity(r),
                ]);
            }
        }
        result
    };
    let expected = simulate_and_record(&mut c);
    assert!(c.w.restore_state(&mut state, None));
    assert_eq!(simulate_and_record(&mut c), expected);
}
