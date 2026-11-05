//! Hair settings on the CPU: gradients, materials, resampling, splitting into simulated and
//! rendered strands, and the derived per vertex data.

use glam::{Quat, Vec3, Vec4};
use luna_physics_hair::*;

fn approx(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn approx3(a: Vec3, b: Vec3, tol: f32) -> bool {
    (a - b).length() <= tol
}

/// A soft material that simulates all strands and doesn't pull them towards the modeled pose.
fn soft_material() -> Material {
    Material {
        simulation_strands_fraction: 1.0,
        global_pose: Gradient::constant(0.0),
        gravity_factor: Gradient::constant(1.0),
        bend_compliance: 1.0e-4,
        ..Material::default()
    }
}

/// A straight strand starting at `root` with a fixed root.
fn add_strand(
    vertices: &mut Vec<SVertex>,
    strands: &mut Vec<SStrand>,
    root: Vec3,
    delta: Vec3,
    count: u32,
    material: u32,
) {
    let start = vertices.len() as u32;
    for i in 0..count {
        let inv_mass = if i == 0 { 0.0 } else { 1.0 };
        vertices.push(SVertex::new(root + i as f32 * delta, inv_mass));
    }
    strands.push(SStrand::new(start, start + count, material));
}

#[test]
fn gradients_clamp_and_interpolate_and_materials_report_what_they_need() {
    // Sample a gradient
    let sampler = GradientSampler::new(&Gradient::new(1.0, 3.0, 0.25, 0.75));
    assert!(approx(sampler.sample(0.0), 1.0, 1e-6));
    assert!(approx(sampler.sample(0.25), 1.0, 1e-6));
    assert!(approx(sampler.sample(0.5), 2.0, 1e-6));
    assert!(approx(sampler.sample(0.75), 3.0, 1e-6));
    assert!(approx(sampler.sample(1.0), 3.0, 1e-6));
    assert_eq!(sampler.to_vec4(), Vec4::new(4.0, 0.0, 1.0, 3.0));

    // Sample a decreasing gradient
    let reverse = GradientSampler::new(&Gradient::range(3.0, 1.0));
    assert!(approx(reverse.sample(-1.0), 3.0, 1e-6));
    assert!(approx(reverse.sample(0.0), 3.0, 1e-6));
    assert!(approx(reverse.sample(0.5), 2.0, 1e-6));
    assert!(approx(reverse.sample(1.0), 1.0, 1e-6));
    assert!(approx(reverse.sample(2.0), 1.0, 1e-6));

    // Sample along a strand
    let strand = SStrand::new(10, 15, 0);
    assert_eq!(strand.vertex_count(), 5);
    assert!(approx(reverse.sample_strand(&strand, 10), 3.0, 1e-6));
    assert!(approx(reverse.sample_strand(&strand, 12), 2.0, 1e-6));
    assert!(approx(reverse.sample_strand(&strand, 14), 1.0, 1e-6));

    // A step dependent gradient with a ratio of 1 is unchanged
    let g = Gradient::new(0.1, 0.5, 0.2, 0.8);
    let g1 = g.make_step_dependent(1.0);
    assert!(approx(g1.min, 0.1, 1e-6));
    assert!(approx(g1.max, 0.5, 1e-6));
    assert_eq!(g1.min_fraction, 0.2);
    assert_eq!(g1.max_fraction, 0.8);

    // Two steps of 0.1 give 1 - 0.9^2
    let g2 = g.make_step_dependent(2.0);
    assert!(approx(g2.min, 1.0 - 0.9 * 0.9, 1e-6));
    assert!(approx(g2.max, 1.0 - 0.5 * 0.5, 1e-6));

    // Bend compliance is interpolated between the 4 multipliers
    let mut m = Material {
        bend_compliance: 2.0,
        bend_compliance_multiplier: Vec4::new(1.0, 3.0, 5.0, 7.0),
        ..Material::default()
    };
    assert!(approx(m.bend_compliance_at(0.0), 2.0, 1e-6));
    assert!(approx(m.bend_compliance_at(1.0 / 6.0), 4.0, 1e-5));
    assert!(approx(m.bend_compliance_at(1.0 / 3.0), 6.0, 1e-5));
    assert!(approx(m.bend_compliance_at(1.0), 14.0, 1e-5));

    // The default material needs the grid since the grid velocity factor is non zero
    assert!(m.needs_grid());
    assert!(!m.global_pose_only());
    m.grid_velocity_factor = Gradient::constant(0.0);
    assert!(!m.needs_grid());
    m.grid_density_force_factor = 0.1;
    assert!(m.needs_grid());

    // A material without collision that fully follows the global pose isn't simulated
    m.enable_collision = false;
    assert!(!m.global_pose_only());
    m.global_pose = Gradient::constant(1.0);
    assert!(m.global_pose_only());
}

#[test]
fn material_defaults_match_jolt() {
    let m = Material::default();
    assert!(m.enable_collision && m.enable_lra);
    assert_eq!((m.linear_damping, m.angular_damping), (2.0, 2.0));
    assert_eq!(
        (m.max_linear_velocity, m.max_angular_velocity),
        (10.0, 50.0)
    );
    assert_eq!(m.gravity_factor, Gradient::new(0.1, 1.0, 0.2, 0.8));
    assert_eq!(m.friction, 0.2);
    assert_eq!(m.bend_compliance, 1.0e-7);
    assert_eq!(
        m.bend_compliance_multiplier,
        Vec4::new(1.0, 100.0, 100.0, 1.0)
    );
    assert_eq!(m.stretch_compliance, 1.0e-8);
    assert_eq!(m.inertia_multiplier, 10.0);
    assert_eq!(m.hair_radius, Gradient::range(0.001, 0.001));
    assert_eq!(m.world_transform_influence, Gradient::range(0.0, 1.0));
    assert_eq!(m.grid_velocity_factor, Gradient::range(0.05, 0.01));
    assert_eq!(m.grid_density_force_factor, 0.0);
    assert_eq!(m.global_pose, Gradient::new(0.01, 0.0, 0.0, 0.3));
    assert_eq!(m.skin_global_pose, Gradient::new(1.0, 0.0, 0.0, 0.1));
    assert_eq!(m.simulation_strands_fraction, 0.1);
    assert_eq!(m.gravity_preload_factor, 0.0);

    let s = HairSettings::default();
    assert_eq!(s.num_iterations_per_second, 360);
    assert_eq!(s.max_delta_time, 1.0 / 30.0);
    assert_eq!(s.grid_size, [32, 32, 32]);
    assert_eq!(s.simulation_bounds_padding, Vec3::splat(0.1));
    assert_eq!(s.initial_gravity, Vec3::new(0.0, -9.81, 0.0));
}

#[test]
fn resampling_spaces_vertices_evenly_along_each_strand() {
    let mut vertices = vec![
        // L shaped strand with length 2
        SVertex::new(Vec3::new(0.0, 0.0, 0.0), 0.0),
        SVertex::new(Vec3::new(1.0, 0.0, 0.0), 1.0),
        SVertex::new(Vec3::new(1.0, 1.0, 0.0), 1.0),
        // Straight strand with length 3
        SVertex::new(Vec3::new(0.0, 0.0, 5.0), 0.0),
        SVertex::new(Vec3::new(0.0, -3.0, 5.0), 1.0),
    ];
    let mut strands = vec![SStrand::new(0, 3, 0), SStrand::new(3, 5, 1)];

    HairSettings::resample(&mut vertices, &mut strands, 5);

    assert_eq!(strands, [SStrand::new(0, 5, 0), SStrand::new(5, 10, 1)]);
    assert_eq!(vertices.len(), 10);
    let expected = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.5, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(1.0, 0.5, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 5.0),
        Vec3::new(0.0, -0.75, 5.0),
        Vec3::new(0.0, -1.5, 5.0),
        Vec3::new(0.0, -2.25, 5.0),
        Vec3::new(0.0, -3.0, 5.0),
    ];
    // Inverse mass is interpolated and then rounded to 0 or 1
    let expected_inv_mass = [0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    for i in 0..10 {
        assert!(approx3(vertices[i].position, expected[i], 1e-5), "{i}");
        assert_eq!(vertices[i].inv_mass, expected_inv_mass[i], "{i}");
    }
    assert!(approx(strands[0].measure_length(&vertices), 2.0, 1e-5));
    assert!(approx(strands[1].measure_length(&vertices), 3.0, 1e-5));
}

#[test]
fn init_render_and_simulation_strands_simulates_a_fraction_per_material_and_attaches_the_rest() {
    let mut m0 = soft_material();
    m0.simulation_strands_fraction = 0.5;
    let mut m1 = soft_material();
    m1.simulation_strands_fraction = 0.0; // Still gives 1 simulated strand

    // Interleaved strands of 2 materials
    let mut vertices = Vec::new();
    let mut strands = Vec::new();
    let down = Vec3::new(0.0, -0.1, 0.0);
    add_strand(&mut vertices, &mut strands, Vec3::ZERO, down, 5, 0);
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::new(0.0, 0.0, 1.0),
        down,
        4,
        1,
    );
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::new(0.1, 0.0, 0.0),
        down,
        5,
        0,
    );
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::new(0.2, 0.0, 0.0),
        down,
        5,
        0,
    );
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::new(0.1, 0.0, 1.0),
        down,
        4,
        1,
    );
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::new(0.3, 0.0, 0.0),
        down,
        5,
        0,
    );

    let mut settings = HairSettings {
        materials: vec![m0, m1],
        ..HairSettings::default()
    };
    settings.init_render_and_simulation_strands(&vertices, &strands);

    // Every strand is rendered
    assert_eq!(settings.render_strands.len(), strands.len());
    for (r, s) in settings.render_strands.iter().zip(&strands) {
        assert_eq!((r.start_vtx, r.end_vtx), (s.start_vtx, s.end_vtx));
    }
    assert_eq!(settings.render_vertices.len(), vertices.len());
    for (r, v) in settings.render_vertices.iter().zip(&vertices) {
        assert_eq!(r.position, v.position);
    }

    // Simulated strands per material
    let mut num_simulated = [0; 2];
    for s in &settings.sim_strands {
        num_simulated[s.material_index as usize] += 1;
    }
    assert_eq!(num_simulated, [2, 1]);

    // Each simulated strand is a copy of an input strand with the same material
    for s in &settings.sim_strands {
        let source = strands.iter().find(|i| {
            i.material_index == s.material_index
                && i.vertex_count() == s.vertex_count()
                && vertices[i.start_vtx as usize].position
                    == settings.sim_vertices[s.start_vtx as usize].position
        });
        let source = source.expect("simulated strand has a source strand");
        for v in 0..s.vertex_count() {
            let sim = &settings.sim_vertices[(s.start_vtx + v) as usize];
            let input = &vertices[(source.start_vtx + v) as usize];
            assert_eq!(sim.position, input.position);
            assert_eq!(sim.inv_mass, input.inv_mass);
        }
    }

    // Each render vertex is attached to the closest vertex of a simulated strand of its material
    for input in &strands {
        for v in input.start_vtx..input.end_vtx {
            let sim_vtx = settings.render_vertices[v as usize].influences[0].vertex_index;
            assert!((sim_vtx as usize) < settings.sim_vertices.len());
            let sim_strand = settings
                .sim_strands
                .iter()
                .find(|s| sim_vtx >= s.start_vtx && sim_vtx < s.end_vtx)
                .expect("attached to a simulated strand");
            assert_eq!(sim_strand.material_index, input.material_index);
            // All strands are parallel, so the vertex at the same height is the closest
            assert_eq!(sim_vtx - sim_strand.start_vtx, v - input.start_vtx);
        }
    }

    let max_dist_sq = settings.init();
    assert_eq!(max_dist_sq, 0.0); // No scalp
    for rv in &settings.render_vertices {
        // Weights are normalized
        let total: f32 = rv.influences.iter().map(|i| i.weight).sum();
        assert!(approx(total, 1.0, 1e-6));

        // The position relative to the simulated vertex rotates back to the original offset
        let inf = &rv.influences[0];
        let sv = &settings.sim_vertices[inf.vertex_index as usize];
        let bishop = Quat::from_vec4(sv.bishop);
        assert!(approx3(
            bishop * inf.relative_position,
            rv.position - sv.position,
            1e-5
        ));
    }
}

#[test]
fn init_derives_strand_fractions_rod_lengths_and_bounds() {
    let mut vertices = Vec::new();
    let mut strands = Vec::new();
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::ZERO,
        Vec3::new(0.05, 0.0, 0.0),
        10,
        0,
    );
    let mut settings = HairSettings {
        materials: vec![soft_material()],
        ..HairSettings::default()
    };
    settings.init_render_and_simulation_strands(&vertices, &strands);
    settings.init();

    assert_eq!(settings.max_vertices_per_strand, 10);
    for (i, v) in settings.sim_vertices.iter().enumerate() {
        assert!(approx(v.strand_fraction, i as f32 / 9.0, 1e-6), "{i}");
        if i < 9 {
            assert!(approx(v.length, 0.05, 1e-6), "{i}");
            // A straight strand along X: the Bishop frame's Z axis is the rod direction
            let q = Quat::from_vec4(v.bishop);
            assert!(approx3(q * Vec3::Z, Vec3::X, 1e-6), "{i}");
        }
    }
    // Straight rods have no rest rotation between them
    for v in &settings.sim_vertices[1..9] {
        assert!(Quat::from_vec4(v.omega0).abs_diff_eq(Quat::IDENTITY, 1e-6));
    }
    let b = settings.simulation_bounds;
    assert!(approx3(b.min.into(), Vec3::splat(-0.1), 1e-6));
    assert!(approx3(b.max.into(), Vec3::new(0.55, 0.1, 0.1), 1e-6));

    // The neutral density adds up to the mass of the moving vertices
    let total: f32 = settings.neutral_density.iter().sum();
    assert!(approx(total, 9.0, 1e-4));
    assert_eq!(settings.neutral_density.len(), 32 * 32 * 32);
}

#[test]
fn binary_state_round_trips_and_rejects_cut_off_data() {
    let mut vertices = Vec::new();
    let mut strands = Vec::new();
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::ZERO,
        Vec3::new(0.05, -0.01, 0.0),
        10,
        0,
    );
    let mut settings = HairSettings {
        materials: vec![soft_material()],
        scalp_vertices: vec![
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(0.0, 0.0, 1.0),
        ],
        scalp_triangles: vec![[0, 2, 1]],
        ..HairSettings::default()
    };
    settings.init_render_and_simulation_strands(&vertices, &strands);
    settings.init();
    assert_eq!(settings.skin_points.len(), 1);

    let data = settings.save_binary_state();
    let restored = HairSettings::restore_binary_state(&data).expect("restores");
    assert_eq!(restored, settings);
    assert!(HairSettings::restore_binary_state(&data[..data.len() - 4]).is_none());
    let mut longer = data.clone();
    longer.push(0);
    assert!(HairSettings::restore_binary_state(&longer).is_none());
}
