//! Acceptance scenes of soft bodies against rigid bodies: draping, bouncing on terrain, a skinned
//! cape, pushing boxes, friction, vertex radius and resting on every shape type.

use super::scenes::create_sphere;
use super::*;
use crate::collision::{AllHitCollector, DefaultShapeFilter, RayCastResult};
use crate::geometry::IndexedTriangle;
use crate::query::RRayCast;
use crate::shape::{
    CapsuleShape, ConvexHullShapeSettings, CylinderShape, HeightFieldShapeSettings,
    MeshShapeSettings, ShapeRef, ShapeSettings, SphereShape, SphereShapeSettings,
    StaticCompoundShapeSettings, TaperedCapsuleShapeSettings, TaperedCylinderShapeSettings,
};
use glam::Mat4;

fn static_body(c: &mut Ctx, shape: ShapeRef, position: Vec3A) -> BodyId {
    c.create_body(
        &BodyCreationSettings::new(
            shape,
            to_rvec3(position),
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    )
}

fn vertex_positions(c: &Ctx, id: BodyId) -> Vec<Vec3A> {
    (0..soft(c, id).vertices().len())
        .map(|i| vertex_position(c, id, i))
        .collect()
}

fn max_vertex_speed(c: &Ctx, id: BodyId) -> f32 {
    soft(c, id)
        .vertices()
        .iter()
        .map(|v| v.velocity.length())
        .fold(0.0, f32::max)
}

fn soft_mut(c: &mut Ctx, id: BodyId) -> &mut SoftBodyMotionProperties {
    c.w.body_mut(id).unwrap().soft_body_mut().unwrap()
}

/// A shape, where it is, its top and its signed distance function.
type Obstacle<'a> = (ShapeRef, Vec3A, f32, &'a dyn Fn(Vec3A) -> f32);

#[test]
fn a_cloth_drapes_over_a_sphere_and_a_box_and_comes_to_rest_on_them() {
    const N: u32 = 31;
    let sphere_distance = |p: Vec3A| (p - Vec3A::new(0.0, 0.5, 0.0)).length() - 0.5;
    // A 0.8 m box with edges rounded by 0.05 m.
    let box_distance = |p: Vec3A| {
        let q = (p - Vec3A::new(0.0, 0.4, 0.0)).abs() - Vec3A::splat(0.35);
        q.max(Vec3A::ZERO).length() + q.max_element().min(0.0) - 0.05
    };
    let obstacles: [Obstacle; 2] = [
        (
            Arc::new(SphereShape::new(0.5)),
            Vec3A::new(0.0, 0.5, 0.0),
            1.0,
            &sphere_distance,
        ),
        (
            Arc::new(BoxShape::new(Vec3A::splat(0.4), 0.05)),
            Vec3A::new(0.0, 0.4, 0.0),
            0.8,
            &box_distance,
        ),
    ];
    for (shape, position, top, distance) in obstacles {
        let mut c = Ctx::default();
        c.create_floor();
        static_body(&mut c, shape, position);
        let mut s = create_cloth(
            N,
            N,
            0.1,
            |_, _| 1.0,
            VertexAttributes::new(1.0e-4, 1.0e-4, f32::MAX, LraType::None),
            BendType::Distance,
        );
        s.optimize();
        let mut sb = SoftBodyCreationSettings::new(
            Arc::new(s),
            RVec3::new(0.0, 1.5, 0.0),
            Quat::IDENTITY,
            layers::MOVING,
        );
        sb.friction = 1.0;
        let id = add_soft_body(&mut c, &sb);
        let mut deepest = f32::MIN;
        for _ in 0..300 {
            c.simulate_single_step();
            for p in vertex_positions(&c, id) {
                deepest = deepest.max(-distance(p)).max(-p.y);
            }
        }
        // No vertex ever passes into the obstacle or the floor.
        assert!(deepest < 0.01, "{deepest}");
        // The middle of the cloth lies on top, its edges hang down to the floor and it rests.
        assert_approx(vertex_position(&c, id, (N * N / 2) as usize).y, top, 0.02);
        assert!(vertex_positions(&c, id).iter().any(|p| p.y < 0.02));
        assert!(!c.w.is_active(id) || max_vertex_speed(&c, id) < 0.05);
    }
}

/// A 10 x 10 m mesh of 0.5 m cells with waves up to 0.1 m high, faces up.
fn wavy_terrain() -> ShapeRef {
    const N: u32 = 21;
    let mut vertices = Vec::new();
    for j in 0..N {
        for i in 0..N {
            let (x, z) = (-5.0 + 0.5 * i as f32, -5.0 + 0.5 * j as f32);
            vertices.push(Vec3::new(x, 0.1 * (1.3 * x).sin() * (0.9 * z).cos(), z));
        }
    }
    let mut triangles = Vec::new();
    for j in 0..N - 1 {
        for i in 0..N - 1 {
            let a = i + j * N;
            let (b, c, d) = (a + 1, a + N, a + N + 1);
            triangles.push(IndexedTriangle::new(a, c, b));
            triangles.push(IndexedTriangle::new(b, c, d));
        }
    }
    MeshShapeSettings::new(vertices, triangles, Vec::new())
        .create()
        .unwrap()
}

#[test]
fn a_pressurized_ball_bounces_on_a_mesh_terrain_and_settles_above_it() {
    let mut c = Ctx::default();
    let terrain = static_body(&mut c, wavy_terrain(), Vec3A::ZERO);
    let mut sb = SoftBodyCreationSettings::new(
        Arc::new(create_sphere(0.5, 10, 20)),
        RVec3::new(0.3, 2.5, 0.2),
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.pressure = 5000.0;
    let id = add_soft_body(&mut c, &sb);
    let terrain = c.body(terrain).transformed_shape();
    let (mut heights, mut deepest, mut volume_in_flight) = (Vec::new(), f32::MIN, 0.0);
    for step in 0..600 {
        c.simulate_single_step();
        if step == 20 {
            volume_in_flight = soft(&c, id).volume();
        }
        heights.push(c.position(id).y);
        for p in vertex_positions(&c, id) {
            // The ground is 1 - 2 * fraction above the vertex.
            let mut hit = RayCastResult::default();
            let ray = RRayCast::new(to_rvec3(p + Vec3A::Y), Vec3A::NEG_Y * 2.0);
            if terrain.cast_ray(&ray, &mut hit) {
                deepest = deepest.max(1.0 - 2.0 * hit.fraction);
            }
        }
    }
    assert!(deepest < 0.01, "{deepest}");
    // The first impact squashes the ball, the pressure throws it up again.
    let lowest = (0..120)
        .min_by(|&a, &b| heights[a].total_cmp(&heights[b]))
        .unwrap();
    let peak = heights[lowest..lowest + 60]
        .iter()
        .copied()
        .fold(f32::MIN, f32::max);
    assert!(peak - heights[lowest] > 0.5, "{} {}", heights[lowest], peak);
    // It settles (the pressure keeps it quivering a little), keeping its inflated volume.
    let last_second = &heights[540..];
    let (low, high) = last_second
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), &y| (l.min(y), h.max(y)));
    assert!(high - low < 0.02, "{low} {high}");
    assert_approx(soft(&c, id).volume() / volume_in_flight, 1.0, 0.05);
}

#[test]
fn a_dropped_soft_cube_bounces_like_in_the_reference_engine_with_and_without_restitution() {
    let heights = |restitution: f32| {
        let mut c = Ctx::default();
        c.create_floor();
        let mut sb = SoftBodyCreationSettings::new(
            Arc::new(SoftBodySharedSettings::create_cube(5, 0.25)),
            RVec3::new(0.0, 3.0, 0.0),
            Quat::IDENTITY,
            layers::MOVING,
        );
        sb.restitution = restitution;
        let id = add_soft_body(&mut c, &sb);
        (0..120)
            .map(|_| {
                c.simulate_single_step();
                c.position(id).y
            })
            .collect::<Vec<_>>()
    };
    // Heights from a build of the reference engine: the cube lands after 45 steps, peaks after
    // 61 and settles. Restitution acts per vertex, so the bottom vertices bounce off and the cube
    // as a whole rebounds less.
    for (restitution, landed, peak, settled) in
        [(0.0, 0.5391, 0.9099, 0.5046), (0.9, 0.5328, 0.8037, 0.4979)]
    {
        let h = heights(restitution);
        assert_approx(h[45], landed, 1.0e-3);
        assert_approx(h[60], peak, 1.0e-3);
        assert_approx(h[115], settled, 1.0e-3);
    }
}

const CAPE_X: u32 = 10;
const CAPE_Z: u32 = 50;
const CAPE_SPACING: f32 = 0.5;
const CAPE_JOINTS: usize = 11;
const CAPE_Y: f32 = 20.0;

/// World space joints of a chain along z that waves up and down more and more over two seconds.
fn cape_pose(time: f32) -> Vec<Mat4> {
    let length = (CAPE_Z - 1) as f32 * CAPE_SPACING;
    let mut pose = vec![Mat4::from_translation(Vec3::new(
        0.0,
        CAPE_Y,
        -0.5 * length,
    ))];
    for i in 1..CAPE_JOINTS {
        let amplitude = 0.25 * time.min(2.0);
        let local = Mat4::from_rotation_x(amplitude * (0.25 * PI * i as f32 + 2.0 * time).sin())
            * Mat4::from_translation(Vec3::new(0.0, 0.0, length / (CAPE_JOINTS - 1) as f32));
        pose.push(pose[i - 1] * local);
    }
    pose
}

/// A cloth with its first and last rows kinematic, skinned to the two joints closest to each
/// vertex: dynamic vertices stay within 2 m of the skin and 0.1 m in front of it.
fn cape_settings() -> SoftBodySharedSettings {
    let mut s = create_cloth(
        CAPE_X,
        CAPE_Z,
        CAPE_SPACING,
        |_, z| if z == 0 || z == CAPE_Z - 1 { 0.0 } else { 1.0 },
        VertexAttributes::new(1.0e-5, 1.0e-5, 1.0e-5, LraType::None),
        BendType::None,
    );
    for e in &mut s.edge_constraints {
        e.compliance = 1.0e-3;
    }
    let bind_pose: Vec<Mat4> = cape_pose(0.0)
        .into_iter()
        .map(|m| Mat4::from_translation(Vec3::new(0.0, -CAPE_Y, 0.0)) * m)
        .collect();
    for (i, m) in bind_pose.iter().enumerate() {
        s.inv_bind_matrices.push(InvBind {
            joint_index: i as u32,
            inv_bind: m.inverse(),
        });
    }
    for v in 0..s.vertices.len() {
        let vertex = s.vertices[v];
        let max_distance = if vertex.inv_mass > 0.0 { 2.0 } else { 0.0 };
        let mut skinned = Skinned::new(v as u32, max_distance, 0.1, 40.0);
        let mut by_distance: Vec<(f32, u32)> = bind_pose
            .iter()
            .enumerate()
            .map(|(i, m)| ((vertex.position.z - m.w_axis.z).abs(), i as u32))
            .collect();
        by_distance.sort_by(|a, b| a.0.total_cmp(&b.0));
        let [(d0, j0), (d1, j1)] = [by_distance[0], by_distance[1]];
        if d0 == 0.0 {
            skinned.weights[0] = SkinWeight {
                inv_bind_index: j0,
                weight: 1.0,
            };
        } else {
            skinned.weights[0] = SkinWeight {
                inv_bind_index: j0,
                weight: 1.0 / d0,
            };
            skinned.weights[1] = SkinWeight {
                inv_bind_index: j1,
                weight: 1.0 / d1,
            };
            skinned.normalize_weights();
        }
        s.skinned_constraints.push(skinned);
    }
    s.calculate_skinned_constraint_normals();
    s.optimize();
    s
}

/// Skins the cape to the pose at `time`, relative to its center of mass.
fn skin_cape(c: &mut Ctx, id: BodyId, time: f32, hard_skin_all: bool) {
    let com = to_vec3a(c.body(id).center_of_mass_position());
    let offset = Mat4::from_translation(-Vec3::from(com));
    let pose: Vec<Mat4> = cape_pose(time).into_iter().map(|m| offset * m).collect();
    c.w.skin_soft_body_vertices(id, &pose, hard_skin_all);
}

#[test]
fn a_skinned_cape_follows_its_animated_joints_held_by_max_distances_and_back_stops() {
    let mut c = Ctx::default();
    c.create_floor();
    let s = Arc::new(cape_settings());
    let sb = SoftBodyCreationSettings::new(
        s.clone(),
        RVec3::new(0.0, CAPE_Y as crate::math::Real, 0.0),
        Quat::IDENTITY,
        layers::MOVING,
    );
    let id = add_soft_body(&mut c, &sb);
    skin_cape(&mut c, id, 0.0, true);
    let mut time = 0.0;
    let mut deepest_behind = 0.0f32;
    let mut tail_heights = Vec::new();
    for _ in 0..240 {
        time += c.dt;
        skin_cape(&mut c, id, time, false);
        c.simulate_single_step();

        let soft = soft(&c, id);
        let (skin_position, skin_rotation) = soft.skinned_vertex_transform();
        let skin_position = to_vec3a(skin_position);
        let skin = soft
            .skinned_vertex_positions()
            .zip(soft.skinned_vertex_normals());
        for (k, (local, normal)) in skin.enumerate() {
            let target = skin_position + skin_rotation * local;
            let normal = skin_rotation * normal;
            let p = vertex_position(&c, id, k);
            if s.vertices[k].inv_mass == 0.0 {
                assert_vec_approx(p, target, 1.0e-4);
                continue;
            }
            // Within 2 m of the skin and outside the 40 m back stop sphere 0.1 m behind it, up
            // to what the edges that are solved after the skin pull.
            assert!((p - target).length() < 2.0 + 0.01);
            let center = target - normal * 40.1;
            assert!((p - center).length() > 40.0 - 0.01);
            deepest_behind = deepest_behind.max(-(p - target).dot(normal));
        }
        tail_heights.push(vertex_position(&c, id, s.vertices.len() - 1).y);
        if tail_heights.len() == 40 {
            // Values from a build of the reference engine. The whipping cloth amplifies rounding
            // differences quickly, so later steps only agree to centimeters.
            let v255 = Vec3A::new(0.2474715, 19.616795, 0.1621034);
            let v403 = Vec3A::new(-0.761743, 20.495174, 8.172874);
            assert_vec_approx(vertex_position(&c, id, 255), v255, 2.0e-4);
            assert_vec_approx(vertex_position(&c, id, 403), v403, 2.0e-4);
        }
    }
    // Gravity pulls the cloth down onto its back stops.
    assert!(deepest_behind > 0.05, "{deepest_behind}");
    // The kinematic tail waves with the joints.
    let (low, high) = tail_heights
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), &y| (l.min(y), h.max(y)));
    assert!(high - low > 1.0, "{low} {high}");
}

/// A listener that makes every rigid body touching a soft body immovable.
struct Immovable;

impl SoftBodyContactListener for Immovable {
    fn on_soft_body_contact_validate(
        &self,
        _soft_body: &Body,
        _other: &Body,
        settings: &mut SoftBodyContactSettings,
    ) -> SoftBodyValidateResult {
        settings.inv_mass_scale2 = 0.0;
        settings.inv_inertia_scale2 = 0.0;
        SoftBodyValidateResult::AcceptContact
    }

    fn on_soft_body_contact_added(&self, _soft_body: &Body, _manifold: &SoftBodyManifold) {}
}

#[test]
fn a_moving_soft_cube_wakes_and_pushes_a_light_box_unless_the_listener_makes_it_immovable() {
    for immovable in [false, true] {
        let mut c = Ctx::default();
        c.zero_gravity();
        if immovable {
            c.w.set_soft_body_contact_listener(Some(Arc::new(Immovable)));
        }
        let mut b = BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::splat(0.25), 0.05)),
            RVec3::new(1.5, 0.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        );
        b.override_mass_properties = OverrideMassProperties::CalculateInertia;
        b.mass_properties_override.mass = 1.0;
        let box_id = c.create_body(&b, Activation::DontActivate);
        let sb = SoftBodyCreationSettings::new(
            Arc::new(SoftBodySharedSettings::create_cube(5, 0.25)),
            RVec3::ZERO,
            Quat::IDENTITY,
            layers::MOVING,
        );
        let cube = add_soft_body(&mut c, &sb);
        for v in soft_mut(&mut c, cube).vertices_mut() {
            v.velocity = Vec3A::new(2.0, 0.0, 0.0);
        }
        c.simulate(1.5);
        if immovable {
            assert_eq!(c.position(box_id), Vec3A::new(1.5, 0.0, 0.0));
            assert!(!c.w.is_active(box_id));
            // The cube stopped against the box.
            assert!(
                c.position(cube).x < 1.0 - 0.5 + 0.05,
                "{}",
                c.position(cube)
            );
        } else {
            assert!(c.w.is_active(box_id));
            // The 125 kg cube carries the 1 kg box along at nearly its own speed.
            assert!(c.velocity(box_id).x > 1.5, "{}", c.velocity(box_id));
            assert!(c.position(box_id).x > 2.5, "{}", c.position(box_id));
        }
    }
}

#[test]
fn friction_slows_a_soft_cube_sliding_over_the_floor() {
    let slide = |friction: f32| {
        let mut c = Ctx::default();
        c.create_floor();
        let mut sb = SoftBodySharedSettings::create_cube(5, 0.25);
        sb.optimize();
        let mut sb = SoftBodyCreationSettings::new(
            Arc::new(sb),
            RVec3::new(0.0, 0.51, 0.0),
            Quat::IDENTITY,
            layers::MOVING,
        );
        sb.friction = friction;
        let id = add_soft_body(&mut c, &sb);
        for v in soft_mut(&mut c, id).vertices_mut() {
            v.velocity = Vec3A::new(0.0, 0.0, 5.0);
        }
        c.simulate(1.0);
        c.position(id).z
    };
    let distances = [0.0, 0.5, 1.0].map(slide);
    assert!(
        distances[0] > distances[1] && distances[1] > distances[2],
        "{distances:?}"
    );
    // Without friction only damping slows it down.
    assert!(distances[0] > 4.5, "{distances:?}");
}

#[test]
fn a_soft_cube_with_a_vertex_radius_rests_that_far_above_the_floor() {
    for radius in [0.0, 0.1] {
        let mut c = Ctx::default();
        c.create_floor();
        let mut sb = SoftBodyCreationSettings::new(
            Arc::new(SoftBodySharedSettings::create_cube(5, 0.25)),
            RVec3::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            layers::MOVING,
        );
        sb.vertex_radius = radius;
        let id = add_soft_body(&mut c, &sb);
        c.simulate(2.0);
        let lowest = vertex_positions(&c, id)
            .iter()
            .map(|p| p.y)
            .fold(f32::MAX, f32::min);
        assert_approx(lowest, radius, 1.0e-3);
    }
}

/// Static shapes centered at (0, 1, 0) on the floor, from round to flat.
fn obstacle_shapes() -> Vec<ShapeRef> {
    let tetrahedron = [
        Vec3A::new(-0.7, -0.5, -0.5),
        Vec3A::new(0.7, -0.5, -0.5),
        Vec3A::new(0.0, -0.5, 0.7),
        Vec3A::new(0.0, 0.7, 0.0),
    ];
    let mut compound = StaticCompoundShapeSettings::new();
    for x in [-0.4, 0.4] {
        compound.add_shape(
            Vec3A::new(x, 0.0, 0.0),
            Quat::IDENTITY,
            SphereShapeSettings::new(0.5),
            0,
        );
    }
    let samples: Vec<f32> = (0..16 * 16)
        .map(|i| 0.05 * ((i % 16) as f32).sin() + 0.05 * ((i / 16) as f32).cos())
        .collect();
    vec![
        Arc::new(SphereShape::new(0.5)),
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
        Arc::new(CapsuleShape::new(0.3, 0.4)),
        TaperedCapsuleShapeSettings::new(0.3, 0.2, 0.5)
            .create()
            .unwrap(),
        Arc::new(CylinderShape::new(0.5, 0.5, 0.05)),
        TaperedCylinderShapeSettings::new(0.5, 0.3, 0.6)
            .create()
            .unwrap(),
        ConvexHullShapeSettings::new(tetrahedron.to_vec())
            .create()
            .unwrap(),
        compound.create().unwrap(),
        wavy_terrain(),
        HeightFieldShapeSettings::new(
            &samples,
            Vec3A::new(-2.0, -0.5, -2.0),
            Vec3A::new(4.0 / 15.0, 1.0, 4.0 / 15.0),
            16,
        )
        .create()
        .unwrap(),
    ]
}

#[test]
fn a_soft_cube_dropped_on_every_shape_type_never_ends_up_inside_it() {
    for (k, shape) in obstacle_shapes().into_iter().enumerate() {
        let mut c = Ctx::default();
        c.create_floor();
        let obstacle = static_body(&mut c, shape, Vec3A::Y);
        let obstacle = c.body(obstacle).transformed_shape();
        let sb = SoftBodySharedSettings::create_cube(5, 0.2);
        let sb = SoftBodyCreationSettings::new(
            Arc::new(sb),
            RVec3::new(0.1, 2.5, 0.05),
            Quat::from_rotation_y(0.3),
            layers::MOVING,
        );
        let id = add_soft_body(&mut c, &sb);
        for _ in 0..12 {
            c.simulate(0.25);
            for p in vertex_positions(&c, id) {
                // A point just off the surface: away from the center, or up for terrain.
                let outward = if k >= 8 {
                    Vec3A::Y
                } else {
                    (p - Vec3A::Y).normalize()
                };
                let mut hits = AllHitCollector::new();
                obstacle.collide_point(
                    to_rvec3(p + 0.01 * outward),
                    &mut hits,
                    &DefaultShapeFilter,
                );
                assert!(hits.hits.is_empty(), "shape {k}: vertex {p} is inside");
                assert!(p.y > -0.01, "shape {k}: vertex {p} is below the floor");
            }
        }
    }
}
