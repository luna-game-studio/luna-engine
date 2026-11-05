//! Hair settings in Jolt's object streams, checked against files Jolt wrote.

use glam::{Mat4, Vec3, Vec4};
use luna_physics::object_stream::{StreamType, read_object, write_object};
use luna_physics_hair::{Gradient, HairSettings, register_object_stream_types};

fn asset(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/assets/jolt/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn hair_settings_written_by_jolt_read_and_write_back_identically() {
    register_object_stream_types();
    for (name, stream_type) in [
        ("hair_settings.tof", StreamType::Text),
        ("hair_settings.bof", StreamType::Binary),
    ] {
        let data = asset(name);
        let h: HairSettings = read_object(&data).unwrap();
        assert_eq!(h.sim_vertices.len(), 4);
        assert_eq!(h.sim_vertices[1].position, Vec3::new(0.1, 0.75, 0.5));
        assert_eq!(h.sim_vertices[0].inv_mass, 0.0);
        assert_eq!(h.sim_vertices[3].inv_mass, 4.0);
        let s = &h.sim_strands[1];
        assert_eq!((s.start_vtx, s.end_vtx, s.material_index), (2, 4, 1));
        let v = &h.render_vertices[1];
        assert_eq!(v.position, Vec3::new(0.2, 0.3, -0.1));
        assert_eq!(v.influences[0].vertex_index, 1);
        assert_eq!(
            v.influences[0].relative_position,
            Vec3::new(0.01, 0.02, 0.03)
        );
        assert_eq!(
            (v.influences[1].vertex_index, v.influences[1].weight),
            (2, 0.25)
        );
        assert_eq!(v.influences[2].vertex_index, u32::MAX);
        assert_eq!(
            (h.render_strands[0].start_vtx, h.render_strands[0].end_vtx),
            (0, 3)
        );
        assert_eq!(h.scalp_vertices[3], Vec3::new(1.0, 0.5, 1.0));
        assert_eq!(h.scalp_triangles, vec![[0, 2, 1], [1, 2, 3]]);
        let bind = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)) * Mat4::from_rotation_y(0.5);
        assert!(h.scalp_inverse_bind_pose[1].abs_diff_eq(bind, 1.0e-6));
        assert_eq!(h.scalp_skin_weights.len(), 8);
        assert_eq!(
            (
                h.scalp_skin_weights[1].joint_idx,
                h.scalp_skin_weights[1].weight
            ),
            (1, 0.375)
        );
        assert_eq!(h.scalp_num_skin_weights_per_vertex, 2);
        assert_eq!(h.num_iterations_per_second, 240);
        assert_eq!(h.max_delta_time, 0.05);
        assert_eq!(h.grid_size, [16, 8, 4]);
        assert_eq!(h.simulation_bounds_padding, Vec3::new(0.2, 0.3, 0.4));
        assert_eq!(h.initial_gravity, Vec3::new(0.0, -9.5, 0.5));
        assert_eq!(h.materials.len(), 2);
        assert_eq!(
            format!("{:?}", h.materials[0]),
            format!("{:?}", luna_physics_hair::Material::default())
        );
        let m = &h.materials[1];
        assert!(!m.enable_collision && !m.enable_lra);
        assert_eq!((m.linear_damping, m.angular_damping), (1.5, 2.5));
        assert_eq!(
            (m.max_linear_velocity, m.max_angular_velocity),
            (11.0, 51.0)
        );
        let g = |min, max, min_fraction, max_fraction| Gradient {
            min,
            max,
            min_fraction,
            max_fraction,
        };
        assert_eq!(m.gravity_factor, g(0.2, 0.9, 0.1, 0.7));
        assert_eq!(m.friction, 0.3);
        assert_eq!(m.bend_compliance, 2.0e-7);
        assert_eq!(
            m.bend_compliance_multiplier,
            Vec4::new(1.0, 50.0, 60.0, 2.0)
        );
        assert_eq!((m.stretch_compliance, m.inertia_multiplier), (3.0e-8, 12.0));
        assert_eq!(m.hair_radius, g(0.002, 0.001, 0.0, 1.0));
        assert_eq!(m.world_transform_influence, g(0.1, 0.9, 0.0, 1.0));
        assert_eq!(m.grid_velocity_factor, g(0.04, 0.02, 0.0, 1.0));
        assert_eq!(m.grid_density_force_factor, 0.5);
        assert_eq!(m.global_pose, g(0.02, 0.001, 0.1, 0.4));
        assert_eq!(m.skin_global_pose, g(0.9, 0.1, 0.05, 0.2));
        assert_eq!(m.simulation_strands_fraction, 0.25);
        assert_eq!(m.gravity_preload_factor, 0.5);
        assert_eq!(write_object(&h, stream_type).unwrap(), data, "{name}");
    }
}
