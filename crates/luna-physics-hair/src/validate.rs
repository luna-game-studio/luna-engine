//! Checks that restored settings can be initialized, uploaded and simulated.

use crate::settings::*;

/// Grid cells per axis a restored groom may ask for.
const MAX_GRID_SIZE: u32 = 1024;
/// Grid cells in total a restored groom may ask for.
const MAX_GRID_CELLS: u64 = 1 << 24;

impl HairSettings {
    /// True when the settings can be used: strands, vertex, triangle, skin weight and material
    /// indices in range, strands of 2 to 255 vertices, a grid of reasonable size and finite
    /// values. Values computed by `init` are not checked.
    pub fn is_valid_input(&self) -> bool {
        let num_sim = self.sim_vertices.len() as u64;
        let num_scalp = self.scalp_vertices.len() as u64;
        let finite = |f: f32| f.is_finite();
        let gradient = |g: &Gradient| {
            [g.min, g.max, g.min_fraction, g.max_fraction]
                .iter()
                .all(|f| f.is_finite())
        };
        let mut simulated = vec![false; self.sim_vertices.len()];
        let strands = !self.sim_strands.is_empty()
            && self.sim_strands.iter().all(|s| {
                let ok = s.start_vtx < s.end_vtx
                    && u64::from(s.end_vtx) <= num_sim
                    && (2..256).contains(&s.vertex_count())
                    && (s.material_index as usize) < self.materials.len();
                if ok {
                    simulated[s.start_vtx as usize..s.end_vtx as usize].fill(true);
                }
                ok
            });
        let [gx, gy, gz] = self.grid_size.map(u64::from);
        strands
            && self.materials.len() <= 256
            && self.sim_vertices.iter().all(|v| {
                v.position.is_finite()
                    && finite(v.inv_mass)
                    && v.inv_mass >= 0.0
                    && finite(v.length)
                    && finite(v.strand_fraction)
                    && v.bishop.is_finite()
                    && v.omega0.is_finite()
            })
            && self.render_strands.iter().all(|s| {
                s.start_vtx <= s.end_vtx && s.end_vtx as usize <= self.render_vertices.len()
            })
            && self.render_vertices.iter().all(|rv| {
                rv.position.is_finite()
                    && rv.influences.iter().all(|inf| {
                        let attached = inf.vertex_index == NO_INFLUENCE
                            || simulated.get(inf.vertex_index as usize) == Some(&true);
                        attached && inf.relative_position.is_finite() && finite(inf.weight)
                    })
            })
            && self.scalp_vertices.iter().all(|v| v.is_finite())
            && self
                .scalp_triangles
                .iter()
                .all(|t| t.iter().all(|&i| u64::from(i) < num_scalp))
            && self.scalp_inverse_bind_pose.iter().all(|m| m.is_finite())
            && (self.scalp_skin_weights.is_empty()
                || self.scalp_skin_weights.len() as u64
                    == num_scalp * u64::from(self.scalp_num_skin_weights_per_vertex))
            && self.scalp_skin_weights.iter().all(|w| {
                (w.joint_idx as usize) < self.scalp_inverse_bind_pose.len() && finite(w.weight)
            })
            && self.num_iterations_per_second > 0
            && finite(self.max_delta_time)
            && self.max_delta_time > 0.0
            && [gx, gy, gz]
                .iter()
                .all(|&g| (1..=u64::from(MAX_GRID_SIZE)).contains(&g))
            && gx * gy * gz <= MAX_GRID_CELLS
            && self.simulation_bounds_padding.is_finite()
            && self.initial_gravity.is_finite()
            && self.materials.iter().all(|m| {
                [
                    m.linear_damping,
                    m.angular_damping,
                    m.max_linear_velocity,
                    m.max_angular_velocity,
                    m.friction,
                    m.bend_compliance,
                    m.stretch_compliance,
                    m.inertia_multiplier,
                    m.grid_density_force_factor,
                    m.simulation_strands_fraction,
                    m.gravity_preload_factor,
                ]
                .iter()
                .all(|f| f.is_finite())
                    && m.bend_compliance_multiplier.is_finite()
                    && [
                        &m.gravity_factor,
                        &m.hair_radius,
                        &m.world_transform_influence,
                        &m.grid_velocity_factor,
                        &m.global_pose,
                        &m.skin_global_pose,
                    ]
                    .iter()
                    .all(|g| gradient(g))
            })
    }

    /// `is_valid_input`, and the values `init` computes agree with it: a skin point per strand
    /// on a scalp triangle (or none), every strand within `max_vertices_per_strand`, a neutral
    /// density per grid cell and finite bounds.
    pub fn is_valid(&self) -> bool {
        let [gx, gy, gz] = self.grid_size.map(u64::from);
        self.is_valid_input()
            && (self.skin_points.is_empty() || self.skin_points.len() == self.sim_strands.len())
            && self.skin_points.iter().all(|p| {
                (p.triangle_index as usize) < self.scalp_triangles.len()
                    && p.u.is_finite()
                    && p.v.is_finite()
            })
            && self.max_vertices_per_strand < 256
            && self
                .sim_strands
                .iter()
                .all(|s| s.vertex_count() <= self.max_vertices_per_strand)
            && self.neutral_density.len() as u64 == gx * gy * gz
            && self.neutral_density.iter().all(|d| d.is_finite())
            && self.density_scale.is_finite()
            && self.simulation_bounds.min.is_finite()
            && self.simulation_bounds.max.is_finite()
    }
}
