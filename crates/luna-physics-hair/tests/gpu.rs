//! The hair simulation on the GPU backends, with the reference engine's test scenarios and
//! expected values. Without an adapter each test prints a skip message and passes.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::f32::consts::PI;
use std::sync::Arc;

use common::*;
use glam::{Affine3A, Quat, Vec3};
use luna_physics::body::{Activation, BodyCreationSettings, MotionType};
use luna_physics::geometry::IndexedTriangle;
use luna_physics::math::{RVec3, Vec3A};
use luna_physics::shape::{
    BoxShapeSettings, MeshShapeSettings, ScaledShapeSettings, ShapeSettings, SphereShapeSettings,
    StaticCompoundShapeSettings,
};
use luna_physics_hair::{Gradient, Hair, HairDrawSettings, HairSettings, Material};
use luna_rhi::{BufferDesc, BufferUsage};

#[test]
fn a_strand_falls_under_gravity_without_stretching_and_teleporting_restores_the_modeled_pose() {
    on_gpus(|device, shaders| {
        let settings = horizontal_strand(soft_material(), 10, 0.05, |_| {});
        let strand = settings.sim_strands[0];
        let rest_length = strand.measure_length(&settings.sim_vertices);
        let world = world();
        let mut hair = new_hair(device, settings, RVec3::ZERO, Quat::IDENTITY);
        let s = hair.settings().clone();

        // The first update teleports the hair to its modeled pose
        update(&mut hair, device, shaders, &world, 0.0);
        for v in strand.start_vtx..strand.end_vtx {
            let v = v as usize;
            assert_near(hair.positions()[v], s.sim_vertices[v].position, 1e-5);
            assert_eq!(hair.velocities()[v], Vec3::ZERO);
            assert_eq!(hair.angular_velocities()[v], Vec3::ZERO);
        }

        simulate(&mut hair, device, shaders, &world, 1.0);

        // The root is fixed
        let root = strand.start_vtx as usize;
        assert_eq!(hair.positions()[root], Vec3::ZERO);
        assert_eq!(hair.velocities()[root], Vec3::ZERO);

        // The tip dropped
        let tip = hair.positions()[strand.end_vtx as usize - 1];
        assert!(tip.y < -0.2, "tip {tip}");

        // No stretch, ordered from root to tip
        assert_approx(
            strand_length(&hair, &strand),
            rest_length,
            0.01 * rest_length,
        );
        for v in strand.start_vtx as usize + 1..strand.end_vtx as usize {
            assert!(hair.positions()[v].y < hair.positions()[v - 1].y);
            assert!(hair.rotations()[v].is_normalized());
        }

        // The render positions of a simulated strand are the simulated positions
        for (v, rv) in s.render_vertices.iter().enumerate() {
            let sim = hair.positions()[rv.influences[0].vertex_index as usize];
            assert_near(hair.render_positions()[v], sim, 1e-5);
        }

        // Teleporting restores the modeled pose
        hair.on_teleported();
        update(&mut hair, device, shaders, &world, 0.0);
        for v in strand.start_vtx as usize..strand.end_vtx as usize {
            assert_near(hair.positions()[v], s.sim_vertices[v].position, 1e-5);
            assert_eq!(hair.velocities()[v], Vec3::ZERO);
        }
        hair.destroy(device).unwrap();
    });
}

#[test]
fn settings_restored_from_binary_state_simulate_identically() {
    on_gpus(|device, shaders| {
        let settings = horizontal_strand(soft_material(), 10, 0.05, |_| {});
        let restored = HairSettings::restore_binary_state(&settings.save_binary_state()).unwrap();
        let world = world();
        let mut hair1 = new_hair(device, settings, RVec3::ZERO, Quat::IDENTITY);
        let mut hair2 = new_hair(device, restored, RVec3::ZERO, Quat::IDENTITY);
        for _ in 0..30 {
            update(&mut hair1, device, shaders, &world, 1.0 / 60.0);
            update(&mut hair2, device, shaders, &world, 1.0 / 60.0);
        }
        assert_eq!(hair1.positions(), hair2.positions());
    });
}

#[test]
fn a_global_pose_only_material_keeps_the_modeled_pose_wherever_the_hair_moves() {
    on_gpus(|device, shaders| {
        // Fully follows the modeled pose
        let m = Material {
            enable_collision: false,
            global_pose: Gradient::constant(1.0),
            ..soft_material()
        };
        let settings = horizontal_strand(m, 10, 0.05, |_| {});
        let world = world();
        let mut hair = new_hair(device, settings, RVec3::ZERO, Quat::IDENTITY);

        // Moving the hair changes nothing in hair space
        hair.set_position(RVec3::new(1.0, 2.0, 3.0));
        hair.set_rotation(Quat::from_axis_angle(Vec3::Y, 0.5 * PI));
        simulate(&mut hair, device, shaders, &world, 1.0);

        // Gravity had no effect
        let s = hair.settings().clone();
        for (v, sv) in s.sim_vertices.iter().enumerate() {
            assert_near(hair.positions()[v], sv.position, 1e-5);
        }
    });
}

#[test]
fn world_transform_influence_decides_whether_hair_moves_with_the_head_or_lags_behind() {
    on_gpus(|device, shaders| {
        for influence in [0.0, 1.0] {
            // Without gravity the hair stays in place
            let m = Material {
                gravity_factor: Gradient::constant(0.0),
                world_transform_influence: Gradient::constant(influence),
                ..soft_material()
            };
            let settings = horizontal_strand(m, 10, 0.05, |_| {});
            let tip_index = settings.sim_strands[0].end_vtx as usize - 1;
            let rest_tip = settings.sim_vertices[tip_index].position;
            let world = world();
            let mut hair = new_hair(device, settings, RVec3::new(1.0, 0.0, 0.0), Quat::IDENTITY);
            simulate(&mut hair, device, shaders, &world, 1.0);

            // The modeled pose holds without gravity
            assert_near(hair.positions()[tip_index], rest_tip, 1e-5);

            // Move the head perpendicular to the strand
            hair.set_position(RVec3::new(1.0, 0.0, 0.1));
            assert_eq!(
                hair.world_transform(),
                Affine3A::from_translation(Vec3::new(1.0, 0.0, 0.1))
            );
            update(&mut hair, device, shaders, &world, 1.0 / 60.0);

            let tip = hair.positions()[tip_index];
            if influence == 0.0 {
                // The hair moves along with the head
                assert_near(tip, rest_tip, 1e-5);
            } else {
                // The hair lags behind in hair space
                assert!(tip.z < -0.01, "influence {influence}: tip {tip}");
            }
        }
    });
}

#[test]
fn a_long_time_step_is_clamped_to_the_max_delta_time() {
    on_gpus(|device, shaders| {
        let mut settings = horizontal_strand(soft_material(), 10, 0.05, |_| {});
        settings.init_compute(device).unwrap();
        let settings = Arc::new(settings);
        let world = world();
        let mut hair1 = hair_for(device, settings.clone(), RVec3::ZERO, Quat::IDENTITY);
        let mut hair2 = hair_for(device, settings.clone(), RVec3::ZERO, Quat::IDENTITY);

        update(&mut hair1, device, shaders, &world, 1.0);
        update(&mut hair2, device, shaders, &world, settings.max_delta_time);
        let tip = settings.sim_strands[0].end_vtx as usize - 1;
        let (tip1, tip2) = (hair1.positions()[tip], hair2.positions()[tip]);
        assert!(tip1.y < 0.0, "tip {tip1}");
        assert_near(tip1, tip2, 1e-6);
    });
}

#[test]
fn the_grid_holds_the_mass_of_the_moving_vertices_and_the_simulation_stays_stable() {
    on_gpus(|device, shaders| {
        let m = Material {
            grid_velocity_factor: Gradient::constant(0.05),
            grid_density_force_factor: 0.1,
            ..soft_material()
        };
        let mut vertices = Vec::new();
        let mut strands = Vec::new();
        for i in 0..3 {
            let root = Vec3::new(0.0, 0.0, 0.1 * i as f32);
            add_strand(&mut vertices, &mut strands, root, Vec3::X * 0.05, 10, 0);
        }
        let settings = create_settings(&vertices, &strands, vec![m], |_| {});
        let world = world();
        let mut hair = new_hair(device, settings, RVec3::ZERO, Quat::IDENTITY);
        update(&mut hair, device, shaders, &world, 1.0 / 60.0);

        // The density adds up to the number of moving vertices
        let mut total_density = 0.0;
        for cell in hair.grid_velocity_and_density() {
            assert!(cell.w >= 0.0);
            total_density += cell.w;
        }
        assert_approx(total_density, 27.0, 1e-3);

        // Stable under simulation
        simulate(&mut hair, device, shaders, &world, 1.0);
        let s = hair.settings().clone();
        for strand in &s.sim_strands {
            let tip = hair.positions()[strand.end_vtx as usize - 1];
            assert!(!tip.is_nan());
            assert!(tip.y < -0.1, "tip {tip}");
            let rest_length = strand.measure_length(&s.sim_vertices);
            assert_approx(
                strand_length(&hair, strand),
                rest_length,
                0.01 * rest_length,
            );
        }
    });
}

#[test]
fn hair_rests_on_every_body_shape_and_ignores_sensors_and_disabled_collision() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Type {
        ConvexHull,
        InsideOutConvexHull,
        CompoundWithSphere,
        Sensor,
        CollisionDisabled,
        Box,
        Mesh,
        Sphere,
    }

    on_gpus(|device, shaders| {
        for ty in [
            Type::ConvexHull,
            Type::InsideOutConvexHull,
            Type::CompoundWithSphere,
            Type::Sensor,
            Type::CollisionDisabled,
            Type::Box,
            Type::Mesh,
            Type::Sphere,
        ] {
            let m = Material {
                hair_radius: Gradient::constant(0.01),
                enable_collision: ty != Type::CollisionDisabled,
                ..soft_material()
            };
            let settings = horizontal_strand(m, 10, 0.05, |s| {
                s.simulation_bounds_padding = Vec3::splat(0.5);
            });
            let strand = settings.sim_strands[0];

            // A floor below the hair
            const FLOOR_TOP: f32 = -0.05;
            let mut world = world();
            let hull = box_hull(Vec3A::new(0.5, 0.05, 0.5));
            let mut floor_position = RVec3::new(0.5, FLOOR_TOP - 0.05, 0.0);
            let shape = match ty {
                Type::ConvexHull | Type::CollisionDisabled | Type::Sensor => hull.clone(),
                Type::InsideOutConvexHull => {
                    ScaledShapeSettings::new(hull.clone(), Vec3A::new(-1.0, 1.0, 1.0))
                        .create()
                        .unwrap()
                }
                Type::CompoundWithSphere => {
                    // A small sphere within the simulation bounds, below the floor
                    let mut compound = StaticCompoundShapeSettings::new();
                    compound.add_shape(Vec3A::ZERO, Quat::IDENTITY, hull.clone(), 0);
                    compound.add_shape(
                        Vec3A::new(0.0, -0.3, 0.0),
                        Quat::IDENTITY,
                        SphereShapeSettings::new(0.05),
                        0,
                    );
                    compound.create().unwrap()
                }
                Type::Box => BoxShapeSettings::new(Vec3A::new(0.5, 0.05, 0.5))
                    .create()
                    .unwrap(),
                Type::Mesh => {
                    // Two triangles at the floor's top, facing up
                    let y = 0.05;
                    let vertices = vec![
                        Vec3::new(-0.5, y, -0.5),
                        Vec3::new(-0.5, y, 0.5),
                        Vec3::new(0.5, y, 0.5),
                        Vec3::new(0.5, y, -0.5),
                    ];
                    let triangles =
                        vec![IndexedTriangle::new(0, 1, 2), IndexedTriangle::new(0, 2, 3)];
                    MeshShapeSettings::new(vertices, triangles, vec![])
                        .create()
                        .unwrap()
                }
                Type::Sphere => {
                    // A large sphere whose top is the floor's top
                    floor_position = RVec3::new(0.5, FLOOR_TOP - 2.0, 0.0);
                    SphereShapeSettings::new(2.0).create().unwrap()
                }
            };
            let layer = if ty == Type::Sensor {
                SENSOR
            } else {
                NON_MOVING
            };
            let mut bcs = BodyCreationSettings::new(
                shape,
                floor_position,
                Quat::IDENTITY,
                MotionType::Static,
                layer,
            );
            bcs.is_sensor = ty == Type::Sensor;
            world.create_and_add_body(&bcs, Activation::DontActivate);

            let mut hair = new_hair(device, settings, RVec3::ZERO, Quat::IDENTITY);
            simulate(&mut hair, device, shaders, &world, 1.0);

            if ty == Type::ConvexHull {
                // A second floor next to the first makes the collision buffers grow
                let bcs = BodyCreationSettings::new(
                    hull.clone(),
                    floor_position + RVec3::new(0.0, 0.0, 0.1),
                    Quat::IDENTITY,
                    MotionType::Static,
                    NON_MOVING,
                );
                world.create_and_add_body(&bcs, Activation::DontActivate);
                simulate(&mut hair, device, shaders, &world, 0.5);
            }

            let min_y = (strand.start_vtx..strand.end_vtx)
                .map(|v| hair.positions()[v as usize].y)
                .fold(f32::MAX, f32::min);
            if matches!(ty, Type::Sensor | Type::CollisionDisabled) {
                // Falls through the floor
                assert!(min_y < FLOOR_TOP - 0.05, "{ty:?}: min y {min_y}");
            } else if ty == Type::Sphere {
                // On a hull through points of the sphere, a little below its top
                assert!(
                    min_y > FLOOR_TOP - 0.15 && min_y < FLOOR_TOP + 0.011,
                    "{ty:?}: min y {min_y}"
                );
            } else {
                // Rests on the floor
                assert_approx(min_y, FLOOR_TOP + 0.01, 1e-5);
            }
            hair.destroy(device).unwrap();
        }
    });
}

#[test]
fn render_strands_follow_their_simulated_strand_also_into_an_external_buffer() {
    on_gpus(|device, shaders| {
        // Two parallel strands, one simulated
        let m = Material {
            simulation_strands_fraction: 0.5,
            ..soft_material()
        };
        let mut vertices = Vec::new();
        let mut strands = Vec::new();
        let delta = Vec3::X * 0.05;
        add_strand(&mut vertices, &mut strands, Vec3::ZERO, delta, 10, 0);
        add_strand(&mut vertices, &mut strands, Vec3::Z * 0.02, delta, 10, 0);
        let mut settings = create_settings(&vertices, &strands, vec![m], |_| {});
        assert_eq!(settings.sim_strands.len(), 1);
        settings.init_compute(device).unwrap();
        let settings = Arc::new(settings);
        let world = world();

        let mut hair = hair_for(device, settings.clone(), RVec3::ZERO, Quat::IDENTITY);
        assert!(hair.render_positions_buffer().is_some());

        // A second hair writes into a buffer of the application
        let external = device
            .create_buffer(&BufferDesc {
                size: settings.render_vertices.len() as u64 * 12,
                usage: BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::VERTEX,
            })
            .unwrap();
        let mut hair_external = Hair::new(settings.clone(), RVec3::ZERO, Quat::IDENTITY, MOVING);
        hair_external.set_render_positions_buffer(external);
        hair_external.init(device).unwrap();
        assert_eq!(hair_external.render_positions_buffer(), Some(external));

        let check = |hair: &Hair, hair_external: &Hair, modeled_pose: bool| {
            for (v, rv) in settings.render_vertices.iter().enumerate() {
                let render_pos = hair.render_positions()[v];
                if modeled_pose {
                    // The render positions are the input positions
                    assert_near(render_pos, rv.position, 1e-5);
                } else {
                    // Render vertices keep their distance to the simulated vertex they follow
                    let sim_vtx = rv.influences[0].vertex_index as usize;
                    let initial = (rv.position - settings.sim_vertices[sim_vtx].position).length();
                    let now = (render_pos - hair.positions()[sim_vtx]).length();
                    assert_approx(now, initial, 1e-4);
                }
                assert_eq!(hair_external.render_positions()[v], render_pos);
            }
        };

        update(&mut hair, device, shaders, &world, 0.0);
        update(&mut hair_external, device, shaders, &world, 0.0);
        check(&hair, &hair_external, true);

        for _ in 0..60 {
            update(&mut hair, device, shaders, &world, 1.0 / 60.0);
            update(&mut hair_external, device, shaders, &world, 1.0 / 60.0);
        }
        let tip = hair.positions()[settings.sim_strands[0].end_vtx as usize - 1];
        assert!(tip.y < -0.1, "tip {tip}");
        check(&hair, &hair_external, false);
    });
}

#[test]
fn drawing_a_simulated_strand_draws_its_rods_at_the_read_back_positions() {
    use luna_physics::debug::DebugRendererRecorder;
    on_gpus(|device, shaders| {
        let settings = horizontal_strand(soft_material(), 10, 0.05, |_| {});
        let strand = settings.sim_strands[0];
        let world = world();
        let position = RVec3::new(0.0, 1.0, 0.0);
        let mut hair = new_hair(device, settings, position, Quat::IDENTITY);
        simulate(&mut hair, device, shaders, &world, 0.5);
        let mut rec = DebugRendererRecorder::new(Vec::new());
        let ds = HairDrawSettings {
            draw_initial_gravity: false,
            ..Default::default()
        };
        hair.draw(&ds, &mut rec);
        let lines = &rec.current_frame().lines;
        assert_eq!(lines.len() as u32, strand.vertex_count() - 1);
        let tip = hair.positions()[strand.end_vtx as usize - 1];
        let drawn_tip = lines.last().unwrap().to;
        assert!(
            (drawn_tip - (position + luna_physics::math::to_rvec3(Vec3A::from(tip)))).length()
                < 1e-5
        );
        hair.destroy(device).unwrap();
    });
}

#[test]
fn a_hair_restored_from_its_saved_state_continues_bit_identically() {
    on_gpus(|device, shaders| {
        // Grid coupled strands colliding with a floor, on a moving head.
        let m = Material {
            grid_velocity_factor: Gradient::constant(0.05),
            grid_density_force_factor: 0.1,
            hair_radius: Gradient::constant(0.01),
            ..soft_material()
        };
        let mut vertices = Vec::new();
        let mut strands = Vec::new();
        for i in 0..3 {
            let root = Vec3::new(0.0, 0.0, 0.1 * i as f32);
            add_strand(&mut vertices, &mut strands, root, Vec3::X * 0.05, 10, 0);
        }
        let mut settings = create_settings(&vertices, &strands, vec![m], |s| {
            s.simulation_bounds_padding = Vec3::splat(0.5);
        });
        settings.init_compute(device).unwrap();
        let settings = Arc::new(settings);
        let mut world = world();
        let floor = BodyCreationSettings::new(
            box_hull(Vec3A::new(1.0, 0.05, 1.0)),
            RVec3::new(0.3, -0.2, 0.0),
            Quat::IDENTITY,
            MotionType::Static,
            NON_MOVING,
        );
        world
            .create_and_add_body(&floor, Activation::DontActivate)
            .unwrap();
        let step = |hair: &mut Hair, device: &mut luna_rhi::Device, frame: u32| {
            hair.set_position(RVec3::new(0.005 * frame as f32, 0.0, 0.0));
            hair.set_rotation(Quat::from_rotation_y(0.01 * frame as f32));
            let dt = if frame == 0 { 0.0 } else { 1.0 / 60.0 };
            hair.update(dt, &glam::Mat4::IDENTITY, None, &world, shaders, device)
                .unwrap();
        };
        let bits = |hair: &Hair| -> Vec<u32> {
            let v3 = |v: &[Vec3]| v.iter().flat_map(|p| p.to_array()).collect::<Vec<_>>();
            let mut all = v3(hair.positions());
            all.extend(v3(hair.velocities()));
            all.extend(v3(hair.angular_velocities()));
            all.extend(hair.rotations().iter().flat_map(|q| q.to_array()));
            all.extend(v3(hair.render_positions()));
            all.into_iter().map(f32::to_bits).collect()
        };

        let mut hair = hair_for(device, settings.clone(), RVec3::ZERO, Quat::IDENTITY);
        for frame in 0..30 {
            step(&mut hair, device, frame);
        }
        // The read holds the state of when it was made, whatever runs after it.
        let mut read = hair.read_state_async(device, true).unwrap();
        for frame in 30..60 {
            step(&mut hair, device, frame);
        }
        hair.read_back_gpu_state(device).unwrap();
        device.wait_idle().unwrap();
        device.poll();
        let state = read.poll().expect("the read landed").unwrap();

        let mut restored = hair_for(device, settings.clone(), RVec3::splat(3.0), Quat::IDENTITY);
        restored.restore_state(device, &state).unwrap();
        for frame in 30..60 {
            step(&mut restored, device, frame);
        }
        restored.read_back_gpu_state(device).unwrap();
        assert!(hair.positions()[9].y < -0.05, "{}", hair.positions()[9]);
        assert!(bits(&hair) == bits(&restored), "the restored hair diverged");

        // Cut off or trailing bytes are refused.
        assert!(
            restored
                .restore_state(device, &state[..state.len() - 1])
                .is_err()
        );
        let mut longer = state.clone();
        longer.push(0);
        assert!(restored.restore_state(device, &longer).is_err());
    });
}
