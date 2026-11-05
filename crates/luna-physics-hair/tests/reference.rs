//! The GPU simulation against positions the reference engine's CPU compute backend produced for
//! the same scenarios (1 s at 60 Hz). Skipped without an adapter.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::*;
use glam::{Quat, Vec3};
use luna_physics::body::{Activation, BodyCreationSettings, MotionType};
use luna_physics::math::{RVec3, Vec3A};
use luna_physics_hair::{Gradient, Material, SStrand, SVertex};

const REFERENCE: &str = include_str!("reference_positions.txt");

fn reference(name: &str) -> Vec<Vec3> {
    let line = REFERENCE
        .lines()
        .find(|l| l.split_whitespace().next() == Some(name))
        .expect("scenario in the reference");
    let v: Vec<f32> = line
        .split_whitespace()
        .skip(1)
        .map(|t| t.parse().unwrap())
        .collect();
    v.as_chunks::<3>()
        .0
        .iter()
        .map(|&c| Vec3::from_array(c))
        .collect()
}

/// Runs a scenario for `frames` 60 Hz updates and returns the simulated positions.
#[allow(clippy::too_many_arguments)]
fn run(
    device: &mut luna_rhi::Device,
    shaders: &luna_physics_hair::HairShaders,
    vertices: &[SVertex],
    strands: &[SStrand],
    material: Material,
    padding: f32,
    floor: bool,
    moving: bool,
    frames: u32,
) -> Vec<Vec3> {
    let mut world = world();
    if floor {
        let bcs = BodyCreationSettings::new(
            box_hull(Vec3A::new(0.5, 0.05, 0.5)),
            RVec3::new(0.5, -0.1, 0.0),
            Quat::IDENTITY,
            MotionType::Static,
            NON_MOVING,
        );
        world.create_and_add_body(&bcs, Activation::DontActivate);
    }
    let settings = create_settings(vertices, strands, vec![material], |s| {
        s.simulation_bounds_padding = Vec3::splat(padding);
    });
    let mut hair = new_hair(device, settings, RVec3::ZERO, Quat::IDENTITY);
    hair.update(0.0, &glam::Mat4::IDENTITY, None, &world, shaders, device)
        .unwrap();
    for f in 1..=frames {
        if moving {
            hair.set_position(RVec3::new(0.3 * (0.1 * f as f32).sin(), 0.0, 0.0));
            hair.set_rotation(Quat::from_axis_angle(Vec3::Y, 0.05 * f as f32));
        }
        hair.update(
            1.0 / 60.0,
            &glam::Mat4::IDENTITY,
            None,
            &world,
            shaders,
            device,
        )
        .unwrap();
    }
    hair.read_back_gpu_state(device).unwrap();
    hair.positions().to_vec()
}

#[track_caller]
fn assert_matches(name: &str, got: &[Vec3], tolerance: f32) {
    let want = reference(name);
    assert_eq!(got.len(), want.len());
    let max = got
        .iter()
        .zip(&want)
        .map(|(a, b)| (*a - *b).length())
        .fold(0.0, f32::max);
    println!("{name}: largest distance to the reference {max:e}");
    assert!(max <= tolerance, "{name}: {max} > {tolerance}");
}

fn straight(count: usize) -> (Vec<SVertex>, Vec<SStrand>) {
    let mut vertices = Vec::new();
    let mut strands = Vec::new();
    for i in 0..count {
        let root = Vec3::new(0.0, 0.0, 0.1 * i as f32);
        add_strand(&mut vertices, &mut strands, root, Vec3::X * 0.05, 10, 0);
    }
    (vertices, strands)
}

#[test]
fn a_falling_strand_matches_the_reference() {
    on_gpus(|device, shaders| {
        let (v, s) = straight(1);
        let got = run(
            device,
            shaders,
            &v,
            &s,
            soft_material(),
            0.1,
            false,
            false,
            60,
        );
        assert_matches("gravity", &got, 1e-4);
    });
}

#[test]
fn a_strand_on_a_convex_hull_floor_matches_the_reference() {
    on_gpus(|device, shaders| {
        let (v, s) = straight(1);
        let m = Material {
            hair_radius: Gradient::constant(0.01),
            ..soft_material()
        };
        let got = run(device, shaders, &v, &s, m, 0.5, true, false, 60);
        assert_matches("floor", &got, 1e-4);
    });
}

#[test]
fn strands_coupled_by_the_grid_match_the_reference() {
    on_gpus(|device, shaders| {
        let (v, s) = straight(3);
        let m = Material {
            grid_velocity_factor: Gradient::constant(0.05),
            grid_density_force_factor: 0.1,
            ..soft_material()
        };
        // After one frame the grid forces match closely. The density force then acts on the
        // fixed point rounding of the grid, so float differences (fused multiply-adds) grow to
        // millimeters over a second.
        let got = run(device, shaders, &v, &s, m, 0.1, false, false, 1);
        assert_matches("grid_one_frame", &got, 1e-6);
        let got = run(device, shaders, &v, &s, m, 0.1, false, false, 60);
        assert_matches("grid", &got, 5e-3);
    });
}

#[test]
fn a_curly_strand_on_a_moving_turning_head_matches_the_reference() {
    on_gpus(|device, shaders| {
        let vertices: Vec<SVertex> = (0..16)
            .map(|i| {
                let a = 0.6 * i as f32;
                let p = Vec3::new(0.04 * a.sin(), -0.03 * i as f32, 0.04 * a.cos() - 0.04);
                SVertex::new(p, if i == 0 { 0.0 } else { 1.0 })
            })
            .collect();
        let strands = [SStrand::new(0, 16, 0)];
        let m = Material {
            simulation_strands_fraction: 1.0,
            ..Material::default()
        };
        let got = run(
            device, shaders, &vertices, &strands, m, 0.1, false, true, 60,
        );
        assert_matches("curl", &got, 5e-4);
    });
}
