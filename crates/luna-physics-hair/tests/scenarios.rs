//! Acceptance scenarios: a strand swept by a moving body, gravity preloading of hanging shapes and
//! a skinned scalp on an animated, colliding head. Skipped without an adapter.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::f32::consts::PI;

use common::*;
use glam::{Mat4, Quat, Vec3, Vec4};
use luna_physics::body::{Activation, BodyCreationSettings, MotionType};
use luna_physics::math::{RVec3, Vec3A, to_rvec3, to_vec3a, unit_sphere};
use luna_physics::shape::{ConvexHullShapeSettings, ShapeSettings, StaticCompoundShapeSettings};
use luna_physics_hair::{Gradient, Material, SStrand, SVertex, SkinWeight};

const DT: f32 = 1.0 / 60.0;

fn rvec3(v: Vec3) -> RVec3 {
    to_rvec3(v.into())
}

/// A modeled hanging shape: the offset of a vertex from its strand's line given its fraction
/// along the strand and its index.
type Shape<'a> = &'a dyn Fn(f32, usize) -> Vec3;

fn thin_plate(half_length: f32) -> ConvexHullShapeSettings {
    let mut points = Vec::new();
    for x in [-0.01, 0.01] {
        for y in [-0.5, 0.5] {
            for z in [-half_length, half_length] {
                points.push(Vec3A::new(x, y, z));
            }
        }
    }
    ConvexHullShapeSettings::new(points)
}

#[test]
fn a_kinematic_compound_sweeping_through_a_hanging_strand_pushes_its_tip_ahead() {
    on_gpus(|device, shaders| {
        let mut world = world();
        let vertices = [
            SVertex::new(Vec3::new(0.0, 2.0, 0.0), 0.0),
            SVertex::new(Vec3::ZERO, 1.0),
        ];
        let material = Material {
            hair_radius: Gradient::constant(0.0),
            ..Material::default()
        };
        let settings = create_settings(&vertices, &[SStrand::new(0, 2, 0)], vec![material], |s| {
            s.simulation_bounds_padding = Vec3::ONE;
        });
        // A rotated hair checks that the plates are taken into hair space
        let rotation = Quat::from_rotation_y(0.5 * PI);
        let mut hair = new_hair(device, settings, RVec3::ZERO, rotation);
        update(&mut hair, device, shaders, &world, 0.0);

        // Two plates whose compound center of mass differs from the body position
        let mut compound = StaticCompoundShapeSettings::new();
        compound.add_shape(
            Vec3A::new(0.0, 0.0, -0.5),
            Quat::IDENTITY,
            thin_plate(0.6).create().unwrap(),
            0,
        );
        compound.add_shape(
            Vec3A::new(0.0, 0.0, 0.6),
            Quat::IDENTITY,
            thin_plate(0.5).create().unwrap(),
            0,
        );
        let bcs = BodyCreationSettings::new(
            compound.create().unwrap(),
            RVec3::new(-1.0, 0.0, 0.0),
            Quat::IDENTITY,
            MotionType::Kinematic,
            MOVING,
        );
        let body = world
            .create_and_add_body(&bcs, Activation::Activate)
            .unwrap();

        for _ in 0..120 {
            world.set_linear_and_angular_velocity(body, Vec3A::X, Vec3A::ZERO);
            let plate_x = to_vec3a(world.body(body).unwrap().position()).x;
            update(&mut hair, device, shaders, &world, DT);
            let tip = hair.world_transform().transform_point3(hair.positions()[1]);
            if plate_x > 0.05 {
                assert!(
                    tip.x >= plate_x + 0.01 - 0.02,
                    "the tip at {tip} fell behind the plate at x = {plate_x}"
                );
            }
            assert!(
                tip.distance(Vec3::new(0.0, 2.0, 0.0)) <= 2.01,
                "the strand stretched to {tip}"
            );
            world.update(DT, 1);
        }
        let tip = hair.world_transform().transform_point3(hair.positions()[1]);
        assert!(tip.x > 0.9, "the plate pushed the tip to {tip}");
        assert_approx((tip - Vec3::new(0.0, 2.0, 0.0)).length(), 2.0, 0.01);
    });
}

/// Two hanging strands of `shape(fraction)` around x = -0.1 and x = 0.1, the second preloaded.
fn preload_scenario(shape: Shape) -> (Vec<SVertex>, Vec<SStrand>) {
    const N: usize = 128;
    let mut vertices = Vec::new();
    for x in [-0.1, 0.1] {
        for i in 0..N {
            let fraction = i as f32 / (N - 1) as f32;
            let p = Vec3::new(x, (1.0 - fraction) * 0.5, 0.0) + shape(fraction, i);
            vertices.push(SVertex::new(p, if i == 0 { 0.0 } else { 1.0 }));
        }
    }
    let strands = vec![
        SStrand::new(0, N as u32, 0),
        SStrand::new(N as u32, 2 * N as u32, 1),
    ];
    (vertices, strands)
}

#[test]
fn gravity_preloading_keeps_hanging_zig_zags_and_helices_closer_to_their_modeled_shape() {
    on_gpus(|device, shaders| {
        let zig_zag = |_: f32, i: usize| Vec3::X * if i & 1 == 1 { 0.05 } else { -0.05 };
        let helix = |f: f32, _: usize| {
            let a = 10.0 * 2.0 * PI * f;
            Vec3::new(0.05 * a.sin(), 0.0, 0.05 * a.cos())
        };
        let material = Material {
            global_pose: Gradient::constant(0.0),
            enable_lra: false,
            bend_compliance: 1.0e-8,
            stretch_compliance: 1.0e-10,
            bend_compliance_multiplier: Vec4::new(1.0, 100.0, 100.0, 1.0),
            grid_velocity_factor: Gradient::constant(0.0),
            gravity_preload_factor: 0.0,
            gravity_factor: Gradient::new(1.0, 0.5, 0.2, 0.8),
            simulation_strands_fraction: 1.0,
            ..Material::default()
        };
        let preloaded = Material {
            gravity_preload_factor: 1.0,
            ..material
        };
        // Mean distances to the modeled shape after 2 s, without and with preloading, as the
        // reference engine's CPU compute backend simulates them
        let shapes: [(&str, Shape, [f32; 2]); 2] = [
            ("zig zag", &zig_zag, [1.58884, 1.58708]),
            ("helix", &helix, [0.547431, 0.533545]),
        ];
        for (name, shape, reference_sag) in shapes {
            let world = world();
            let (vertices, strands) = preload_scenario(shape);
            let settings = create_settings(&vertices, &strands, vec![material, preloaded], |s| {
                s.simulation_bounds_padding = Vec3::ONE;
            });
            let sim_strands = settings.sim_strands.clone();
            let modeled: Vec<Vec3> = settings.sim_vertices.iter().map(|v| v.position).collect();
            let mut hair = new_hair(device, settings, RVec3::ZERO, Quat::IDENTITY);
            update(&mut hair, device, shaders, &world, 0.0);
            simulate(&mut hair, device, shaders, &world, 2.0);

            let p = hair.positions();
            assert!(
                p.iter().all(|v| v.is_finite()),
                "{name}: the simulation blew up"
            );
            let sag: Vec<f32> = sim_strands
                .iter()
                .map(|s| {
                    let rest = s.measure_length(&hair.settings().sim_vertices);
                    let length = strand_length(&hair, s);
                    // No long range attachments: the solver's iterations limit the stretch
                    assert!(
                        length <= 1.05 * rest,
                        "{name}: stretched from {rest} to {length}"
                    );
                    let range = s.start_vtx as usize..s.end_vtx as usize;
                    p[range.clone()]
                        .iter()
                        .zip(&modeled[range])
                        .map(|(a, b)| a.distance(*b))
                        .sum::<f32>()
                        / s.vertex_count() as f32
                })
                .collect();
            println!("{name}: mean distance to the modeled shape {sag:?}");
            assert_eq!(sim_strands[1].material_index, 1);
            assert!(sag[1] < sag[0], "{name}: the preloaded strand sagged more");
            assert_approx(sag[0], reference_sag[0], 2.0e-3);
            assert_approx(sag[1], reference_sag[1], 2.0e-3);
        }
    });
}

const HEAD_RADIUS: f32 = 0.1;

/// The head joint (model space) and the scalp joint, which bobs and nods relative to the head.
fn joints(time: f32) -> [Mat4; 2] {
    let head = Mat4::from_rotation_translation(
        Quat::from_rotation_y(0.5 * (1.5 * time).sin())
            * Quat::from_rotation_z(0.2 * (2.0 * time).sin()),
        Vec3::new(0.1 * (2.0 * time).sin(), 1.5, 0.0),
    );
    [head, head * scalp_motion(time)]
}

fn scalp_motion(time: f32) -> Mat4 {
    Mat4::from_rotation_translation(
        Quat::from_rotation_x(0.1 * (5.0 * time).sin()),
        Vec3::new(0.0, 0.01 * (5.0 * time).sin(), 0.0),
    )
}

#[test]
fn strands_on_a_skinned_scalp_follow_the_animated_head_and_hang_around_its_hull() {
    on_gpus(|device, shaders| {
        let mut world = world();
        let head_hull =
            ConvexHullShapeSettings::new(unit_sphere().iter().map(|&v| v * HEAD_RADIUS).collect());
        let [head, _] = joints(0.0);
        let (_, rotation, translation) = head.to_scale_rotation_translation();
        let bcs = BodyCreationSettings::new(
            head_hull.create().unwrap(),
            rvec3(translation),
            rotation,
            MotionType::Kinematic,
            MOVING,
        );
        let head_body = world
            .create_and_add_body(&bcs, Activation::Activate)
            .unwrap();

        // A square scalp patch above the head (head space), skinned to the scalp joint
        let h = 0.06;
        let scalp = vec![
            Vec3::new(-h, 0.11, -h),
            Vec3::new(h, 0.11, -h),
            Vec3::new(h, 0.11, h),
            Vec3::new(-h, 0.11, h),
        ];
        let mut vertices = Vec::new();
        let mut strands = Vec::new();
        for i in 0..8 {
            let a = i as f32 * PI / 4.0;
            let out = Vec3::new(a.cos(), 0.0, a.sin());
            // Down the side of the head, passing it within 6 mm
            let delta = 0.025 * (0.6 * out - 0.8 * Vec3::Y);
            add_strand(
                &mut vertices,
                &mut strands,
                Vec3::new(0.0, 0.11, 0.0) + 0.05 * out,
                delta,
                12,
                0,
            );
        }
        let material = Material {
            simulation_strands_fraction: 1.0,
            ..Material::default()
        };
        let settings = create_settings(&vertices, &strands, vec![material], |s| {
            s.scalp_vertices = scalp.clone();
            s.scalp_triangles = vec![[0, 2, 1], [0, 3, 2]];
            s.scalp_inverse_bind_pose = vec![Mat4::IDENTITY; 2];
            s.scalp_skin_weights = vec![
                SkinWeight {
                    joint_idx: 1,
                    weight: 1.0
                };
                4
            ];
            s.scalp_num_skin_weights_per_vertex = 1;
        });
        let sim_strands = settings.sim_strands.clone();
        let modeled: Vec<Vec3> = settings.sim_vertices.iter().map(|v| v.position).collect();
        let mut hair = new_hair(device, settings, rvec3(translation), rotation);

        let mut closest = f32::MAX;
        for frame in 0..=120 {
            let time = frame as f32 * DT;
            let j = joints(time);
            let (_, rotation, translation) = j[0].to_scale_rotation_translation();
            if frame > 0 {
                world.move_kinematic(head_body, rvec3(translation), rotation, DT);
            }
            hair.set_position(rvec3(translation));
            hair.set_rotation(rotation);
            let dt = if frame == 0 { 0.0 } else { DT };
            hair.update(dt, &j[0].inverse(), Some(&j), &world, shaders, device)
                .unwrap();
            hair.read_back_gpu_state(device).unwrap();
            if frame > 0 {
                world.update(DT, 1);
            }

            // In hair (head) space the roots and scalp only move with the scalp joint
            let skin = scalp_motion(time);
            for (got, bind) in hair.scalp_vertices().iter().zip(&scalp) {
                assert_near(*got, skin.transform_point3(*bind), 1.0e-5);
            }
            let p = hair.positions();
            for s in &sim_strands {
                let root = s.start_vtx as usize;
                assert_near(p[root], skin.transform_point3(modeled[root]), 1.0e-4);
            }
            // The head lags the joint by one frame, the vertices may enter it that far
            for v in p {
                assert!(
                    v.length() >= HEAD_RADIUS - 0.005,
                    "frame {frame}: {v} is inside the head"
                );
                closest = closest.min(v.length());
            }
        }
        println!("closest approach to the head center {closest}");
        assert!(
            closest < HEAD_RADIUS + 0.003,
            "the hair never touched the head"
        );

        for s in &sim_strands {
            let rest = s.measure_length(&hair.settings().sim_vertices);
            let length = strand_length(&hair, s);
            assert!(length <= 1.05 * rest, "stretched from {rest} to {length}");
            let (root, tip) = (
                hair.positions()[s.start_vtx as usize],
                hair.positions()[s.end_vtx as usize - 1],
            );
            let modeled_drop = modeled[s.start_vtx as usize].y - modeled[s.end_vtx as usize - 1].y;
            assert!(
                root.y - tip.y > modeled_drop + 0.005,
                "the strand from {root} to {tip} doesn't sag"
            );
        }
    });
}
