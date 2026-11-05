//! Checks that restored settings can be initialized, uploaded and simulated.

use crate::settings::*;

/// Grid cells per axis a restored groom may ask for.
const MAX_GRID_SIZE: u32 = 1024;
/// Grid cells in total a restored groom may ask for.
const MAX_GRID_CELLS: u64 = 1 << 24;
/// Strongest initial gravity (m/s²), largest gradient value and largest compliance (m/N) of a
/// restored groom; beyond them the unloaded rest pose overflows.
const MAX_GRAVITY: f32 = 1.0e3;
const MAX_GRADIENT: f32 = 1.0e3;
const MAX_COMPLIANCE: f32 = 1.0e3;

/// Largest coordinate of a restored vertex, in hair space.
const MAX_POSITION: f32 = 1.0e6;

fn fits(p: glam::Vec3) -> bool {
    p.is_finite() && p.abs().max_element() <= MAX_POSITION
}

/// Values in their ranges: rates, speeds, friction and compliances not negative, fractions in
/// [0, 1], gradients between fractions in order.
fn is_valid_material(m: &Material) -> bool {
    let fraction = |f: f32| (0.0..=1.0).contains(&f);
    let compliance = |f: f32| (0.0..=MAX_COMPLIANCE).contains(&f);
    let gradient = |g: &Gradient| {
        g.min.abs() <= MAX_GRADIENT
            && g.max.abs() <= MAX_GRADIENT
            && fraction(g.min_fraction)
            && fraction(g.max_fraction)
            && g.min_fraction <= g.max_fraction
    };
    [
        m.linear_damping,
        m.angular_damping,
        m.max_linear_velocity,
        m.max_angular_velocity,
        m.friction,
        m.inertia_multiplier,
        m.grid_density_force_factor,
    ]
    .iter()
    .all(|f| f.is_finite() && *f >= 0.0)
        && compliance(m.bend_compliance)
        && compliance(m.stretch_compliance)
        && m.bend_compliance_multiplier
            .to_array()
            .into_iter()
            .all(compliance)
        && fraction(m.simulation_strands_fraction)
        && fraction(m.gravity_preload_factor)
        && [
            &m.gravity_factor,
            &m.hair_radius,
            &m.world_transform_influence,
            &m.grid_velocity_factor,
            &m.global_pose,
            &m.skin_global_pose,
        ]
        .into_iter()
        .all(gradient)
}

impl HairSettings {
    /// True when the settings can be used: strands, vertex, triangle, skin weight and material
    /// indices in range, strands of 2 to 255 vertices with rods of some length, a grid of 2 to
    /// 1024 cells per axis and finite
    /// values. Values computed by `init` are not checked.
    pub fn is_valid_input(&self) -> bool {
        let num_sim = self.sim_vertices.len() as u64;
        let num_scalp = self.scalp_vertices.len() as u64;
        let finite = |f: f32| f.is_finite();
        let mut simulated = vec![false; self.sim_vertices.len()];
        let strands = !self.sim_strands.is_empty()
            && self.sim_strands.iter().all(|s| {
                let ok = s.start_vtx < s.end_vtx
                    && u64::from(s.end_vtx) <= num_sim
                    && (2..256).contains(&s.vertex_count())
                    && (s.material_index as usize) < self.materials.len()
                    // Every rod has a length.
                    && (s.start_vtx as usize..s.end_vtx as usize - 1).all(|v| {
                        self.sim_vertices[v].position != self.sim_vertices[v + 1].position
                    });
                if ok {
                    simulated[s.start_vtx as usize..s.end_vtx as usize].fill(true);
                }
                ok
            });
        let [gx, gy, gz] = self.grid_size.map(u64::from);
        strands
            && self.materials.len() <= 256
            && self.sim_vertices.iter().all(|v| {
                fits(v.position)
                    // Masses between 1e-9 and 1e9 kg keep the rest pose and solver finite.
                    && (v.inv_mass == 0.0 || (1.0e-9..=1.0e9).contains(&v.inv_mass))
                    && finite(v.length)
                    && finite(v.strand_fraction)
                    && v.bishop.is_finite()
                    && v.omega0.is_finite()
            })
            && self.render_strands.iter().all(|s| {
                s.start_vtx <= s.end_vtx && s.end_vtx as usize <= self.render_vertices.len()
            })
            && self.render_vertices.iter().all(|rv| {
                fits(rv.position)
                    && rv.influences.iter().all(|inf| {
                        let attached = inf.vertex_index == NO_INFLUENCE
                            || simulated.get(inf.vertex_index as usize) == Some(&true);
                        attached && inf.relative_position.is_finite() && finite(inf.weight)
                    })
            })
            && self.scalp_vertices.iter().all(|&v| fits(v))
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
                .all(|&g| (2..=u64::from(MAX_GRID_SIZE)).contains(&g))
            && gx * gy * gz <= MAX_GRID_CELLS
            && self.simulation_bounds_padding.is_finite()
            && self.initial_gravity.length() <= MAX_GRAVITY
            && self.materials.iter().all(is_valid_material)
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
