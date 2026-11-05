//! Debug drawing of a hair from its state read back from the GPU.

use glam::{Affine3A, Quat, Vec3, Vec4};
use luna_physics::debug::{Color, DebugRenderer};
use luna_physics::math::{Vec3A, to_rvec3};

use crate::{GradientSampler, Hair, HairSettings};

/// How [`HairDrawSettings::draw_render_strands`] colors strands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderStrandColor {
    /// A distinct color per render strand.
    PerRenderStrand,
    /// A distinct color per simulated strand the render strand follows.
    #[default]
    PerSimulatedStrand,
    /// The material's gravity factor along the strand, green (0) to red (1).
    GravityFactor,
    WorldTransformInfluence,
    GridVelocityFactor,
    GlobalPose,
    SkinGlobalPose,
}

/// What [`Hair::draw`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HairDrawSettings {
    /// The simulated strands drawn (and the render strands following them), `begin..end`.
    pub simulation_strand_begin: u32,
    pub simulation_strand_end: u32,
    /// The simulated rods, a distinct color per strand.
    pub draw_rods: bool,
    /// The rods in their unloaded pose: the modeled pose without the influence of gravity.
    pub draw_unloaded_rods: bool,
    pub draw_vertex_velocity: bool,
    pub draw_angular_velocity: bool,
    /// The frame of every simulated vertex.
    pub draw_orientations: bool,
    /// The grid density of the modeled pose.
    pub draw_neutral_density: bool,
    /// The current grid density.
    pub draw_grid_density: bool,
    /// The velocity of each grid cell.
    pub draw_grid_velocity: bool,
    /// Where the strand roots attach to the scalp.
    pub draw_skin_points: bool,
    /// Every render strand (slow).
    pub draw_render_strands: bool,
    /// The gravity the unloaded pose is computed for.
    pub draw_initial_gravity: bool,
    pub render_strand_color: RenderStrandColor,
}

impl Default for HairDrawSettings {
    fn default() -> Self {
        Self {
            simulation_strand_begin: 0,
            simulation_strand_end: u32::MAX,
            draw_rods: true,
            draw_unloaded_rods: false,
            draw_vertex_velocity: false,
            draw_angular_velocity: false,
            draw_orientations: false,
            draw_neutral_density: false,
            draw_grid_density: false,
            draw_grid_velocity: false,
            draw_skin_points: false,
            draw_render_strands: false,
            draw_initial_gravity: true,
            render_strand_color: RenderStrandColor::PerSimulatedStrand,
        }
    }
}

/// The simulation state drawing reads (hair space).
pub(crate) struct DrawState<'a> {
    pub positions: &'a [Vec3],
    pub rotations: &'a [Quat],
    pub velocities: &'a [Vec3],
    pub angular_velocities: &'a [Vec3],
    pub grid_velocity_and_density: &'a [Vec4],
    pub render_positions: &'a [Vec3],
    pub scalp_vertices: &'a [Vec3],
}

impl Hair {
    /// Draws the hair as of the last `read_back_gpu_state`.
    pub fn draw(&self, settings: &HairDrawSettings, r: &mut dyn DebugRenderer) {
        let state = DrawState {
            positions: self.positions(),
            rotations: self.rotations(),
            velocities: self.velocities(),
            angular_velocities: self.angular_velocities(),
            grid_velocity_and_density: self.grid_velocity_and_density(),
            render_positions: self.render_positions(),
            scalp_vertices: self.scalp_vertices(),
        };
        draw_state(
            self.settings(),
            &self.world_transform(),
            self.rotation(),
            &state,
            settings,
            r,
        );
    }
}

/// Draws `state` of a hair with `hs` placed by `com` (whose rotation is `rotation`).
pub(crate) fn draw_state(
    hs: &HairSettings,
    com: &Affine3A,
    rotation: Quat,
    state: &DrawState,
    ds: &HairDrawSettings,
    r: &mut dyn DebugRenderer,
) {
    let world = |p: Vec3| to_rvec3(com.transform_point3a(p.into()));
    let drawn = |strand: usize| {
        (ds.simulation_strand_begin as usize..ds.simulation_strand_end as usize).contains(&strand)
    };
    let arrow_size = 0.01 * hs.simulation_bounds.size().min_element();
    let complete = |n: usize, len: usize| n >= len;

    if ds.draw_render_strands && complete(state.render_positions.len(), hs.render_vertices.len()) {
        let mut sim_vertex_to_strand = vec![0usize; hs.sim_vertices.len()];
        for (i, s) in hs.sim_strands.iter().enumerate() {
            sim_vertex_to_strand[s.start_vtx as usize..s.end_vtx as usize].fill(i);
        }
        let follows = |v: u32| hs.render_vertices[v as usize].influences[0].vertex_index as usize;
        for (k, strand) in hs.render_strands.iter().enumerate() {
            let strand_idx = sim_vertex_to_strand[follows(strand.start_vtx)];
            if !drawn(strand_idx) {
                continue;
            }
            let material = &hs.materials[hs.sim_strands[strand_idx].material_index as usize];
            let gradient = match ds.render_strand_color {
                RenderStrandColor::GravityFactor => Some(&material.gravity_factor),
                RenderStrandColor::WorldTransformInfluence => {
                    Some(&material.world_transform_influence)
                }
                RenderStrandColor::GridVelocityFactor => Some(&material.grid_velocity_factor),
                RenderStrandColor::GlobalPose => Some(&material.global_pose),
                RenderStrandColor::SkinGlobalPose => Some(&material.skin_global_pose),
                _ => None,
            };
            let sampler = gradient.map(GradientSampler::new);
            let mut x0 = world(state.render_positions[strand.start_vtx as usize]);
            for v in strand.start_vtx + 1..strand.end_vtx {
                let x1 = world(state.render_positions[v as usize]);
                let color = match (ds.render_strand_color, &sampler) {
                    (RenderStrandColor::PerRenderStrand, _) => Color::distinct(k as u32),
                    (_, Some(s)) => Color::green_red_gradient(
                        s.sample(hs.sim_vertices[follows(v)].strand_fraction),
                    ),
                    _ => Color::distinct(strand_idx as u32),
                };
                r.draw_line(x0, x1, color);
                x0 = x1;
            }
        }
    }

    let sim_complete = complete(state.positions.len(), hs.sim_vertices.len())
        && complete(state.rotations.len(), hs.sim_vertices.len());
    for (i, strand) in hs.sim_strands.iter().enumerate() {
        if !drawn(i) || !sim_complete {
            continue;
        }
        let (start, end) = (strand.start_vtx as usize, strand.end_vtx as usize);
        if ds.draw_rods {
            let color = Color::distinct(i as u32);
            for v in start + 1..end {
                r.draw_line(
                    world(state.positions[v - 1]),
                    world(state.positions[v]),
                    color,
                );
            }
        }
        if ds.draw_unloaded_rods {
            let color = Color::distinct(i as u32).scaled(0.5);
            let mut x0 = world(state.positions[start]);
            let mut q = rotation * state.rotations[start];
            for v in start + 1..end {
                let x1 = x0 + to_rvec3(Vec3A::from(q * Vec3::Z) * hs.sim_vertices[v - 1].length);
                r.draw_line(x0, x1, color);
                q = (q * Quat::from_vec4(hs.sim_vertices[v].omega0)).normalize();
                x0 = x1;
            }
        }
        for v in start..end {
            let pos = state.positions[v];
            if ds.draw_vertex_velocity
                && let Some(&velocity) = state.velocities.get(v)
                && velocity.length_squared() > 1.0e-6
            {
                r.draw_arrow(world(pos), world(pos + velocity), Color::GREEN, arrow_size);
            }
            if ds.draw_angular_velocity
                && let Some(&w) = state.angular_velocities.get(v)
                && w.length_squared() > 1.0e-6
            {
                r.draw_arrow(world(pos), world(pos + 0.1 * w), Color::ORANGE, arrow_size);
            }
            if ds.draw_orientations {
                let frame = *com * Affine3A::from_rotation_translation(state.rotations[v], pos);
                r.draw_coordinate_system(&frame, arrow_size);
            }
        }
    }

    let grid = ds.draw_neutral_density || ds.draw_grid_density || ds.draw_grid_velocity;
    if grid {
        let b = &hs.simulation_bounds;
        r.draw_wire_box_transformed(com, b, Color::GREY);
        let [gx, gy, gz] = hs.grid_size;
        let scale = Vec3::from(b.size()) / Vec3::new(gx as f32, gy as f32, gz as f32);
        let offset = Vec3::from(b.min);
        let marker_size = 0.5 * scale.min_element();
        for z in 0..gz {
            for y in 0..gy {
                for x in 0..gx {
                    let index = (x + y * gx + z * gx * gy) as usize;
                    let pos = world(offset + Vec3::new(x as f32, y as f32, z as f32) * scale);
                    if ds.draw_neutral_density
                        && let Some(&density) = hs.neutral_density.get(index)
                        && density > 0.0
                    {
                        let c = Color::green_red_gradient(density * hs.density_scale);
                        r.draw_marker(pos, c, marker_size);
                    }
                    let Some(&cell) = state.grid_velocity_and_density.get(index) else {
                        continue;
                    };
                    if cell.w <= 0.0 {
                        continue;
                    }
                    if ds.draw_grid_density {
                        let c = Color::green_red_gradient(cell.w * hs.density_scale);
                        r.draw_marker(pos, c, marker_size);
                    }
                    let velocity = cell.truncate();
                    if ds.draw_grid_velocity && velocity.length_squared() > 1.0e-6 {
                        let to = pos + to_rvec3(com.matrix3 * Vec3A::from(velocity));
                        r.draw_arrow(pos, to, Color::YELLOW, arrow_size);
                    }
                }
            }
        }
    }

    if ds.draw_skin_points {
        for (i, sp) in hs.skin_points.iter().enumerate() {
            let Some(tri) = hs.scalp_triangles.get(sp.triangle_index as usize) else {
                continue;
            };
            if !drawn(i)
                || tri
                    .iter()
                    .any(|&k| k as usize >= state.scalp_vertices.len())
            {
                continue;
            }
            let [v0, v1, v2] =
                tri.map(|k| com.transform_point3a(state.scalp_vertices[k as usize].into()));
            r.draw_wire_triangle(to_rvec3(v0), to_rvec3(v1), to_rvec3(v2), Color::YELLOW);
            let point = sp.u * v0 + sp.v * v1 + (1.0 - sp.u - sp.v) * v2;
            let tangent = (v1 - v0).normalize();
            let normal = tangent.cross(v2 - v0).normalize();
            let binormal = tangent.cross(normal);
            let basis = Affine3A::from_mat3_translation(
                glam::Mat3::from_cols(normal.into(), binormal.into(), tangent.into()),
                point.into(),
            );
            r.draw_coordinate_system(&basis, 0.01);
        }
    }

    if ds.draw_initial_gravity {
        let g = hs.initial_gravity;
        let from = to_rvec3(com.translation);
        r.draw_arrow(from, world(g), Color::BLUE, 0.05 * g.length());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Material, SStrand, SVertex};
    use luna_physics::debug::DebugRendererRecorder;
    use luna_physics::math::RVec3;

    /// Two straight strands of 4 vertices, 0.1 apart, along X.
    fn settings() -> HairSettings {
        let mut s = HairSettings::new();
        s.materials.push(Material::default());
        for strand in 0..2 {
            let first = s.sim_vertices.len() as u32;
            for i in 0..4 {
                let p = Vec3::new(0.1 * i as f32, 0.0, strand as f32);
                s.sim_vertices
                    .push(SVertex::new(p, if i == 0 { 0.0 } else { 1.0 }));
            }
            s.sim_strands.push(SStrand::new(first, first + 4, 0));
        }
        s.init();
        s
    }

    fn record(
        hs: &HairSettings,
        com: &Affine3A,
        ds: &HairDrawSettings,
    ) -> luna_physics::debug::RecordedFrame {
        let positions: Vec<Vec3> = hs.sim_vertices.iter().map(|v| v.position).collect();
        let rotations = vec![Quat::IDENTITY; positions.len()];
        let velocities = vec![Vec3::new(0.0, -1.0, 0.0); positions.len()];
        let state = DrawState {
            positions: &positions,
            rotations: &rotations,
            velocities: &velocities,
            angular_velocities: &[],
            grid_velocity_and_density: &[],
            render_positions: &[],
            scalp_vertices: &[],
        };
        let mut rec = DebugRendererRecorder::new(Vec::new());
        let (_, rotation, _) = com.to_scale_rotation_translation();
        draw_state(hs, com, rotation, &state, ds, &mut rec);
        rec.current_frame().clone()
    }

    #[test]
    fn rods_draw_one_line_per_segment_between_the_vertex_world_positions() {
        let hs = settings();
        let com = Affine3A::from_translation(Vec3::new(0.0, 2.0, 0.0));
        let ds = HairDrawSettings {
            draw_initial_gravity: false,
            ..Default::default()
        };
        let f = record(&hs, &com, &ds);
        assert_eq!(f.lines.len(), 6);
        let (a, b) = (f.lines[0].from, f.lines[0].to);
        assert!((a - RVec3::new(0.0, 2.0, 0.0)).length() < 1e-6);
        assert!((b - RVec3::new(0.1, 2.0, 0.0)).length() < 1e-6);
        // Each strand has its own color.
        assert_ne!(f.lines[0].color, f.lines[3].color);
    }

    #[test]
    fn the_strand_range_limits_what_is_drawn_and_velocities_are_arrows() {
        let hs = settings();
        let ds = HairDrawSettings {
            simulation_strand_begin: 1,
            simulation_strand_end: 2,
            draw_rods: false,
            draw_vertex_velocity: true,
            draw_initial_gravity: false,
            ..Default::default()
        };
        let f = record(&hs, &Affine3A::IDENTITY, &ds);
        // 4 vertices of the second strand, an arrow (3 lines) each, pointing down.
        assert_eq!(f.lines.len(), 12);
        assert!(f.lines.iter().all(|l| l.color == Color::GREEN));
        assert!((f.lines[0].from - RVec3::new(0.0, 0.0, 1.0)).length() < 1e-6);
        assert!((f.lines[0].to - RVec3::new(0.0, -1.0, 1.0)).length() < 1e-6);
    }

    #[test]
    fn the_initial_gravity_is_a_blue_arrow_from_the_hair_origin() {
        let hs = settings();
        let ds = HairDrawSettings {
            draw_rods: false,
            ..Default::default()
        };
        let com = Affine3A::from_translation(Vec3::new(1.0, 0.0, 0.0));
        let f = record(&hs, &com, &ds);
        assert_eq!(f.lines.len(), 3);
        assert_eq!(f.lines[0].color, Color::BLUE);
        assert_eq!(f.lines[0].from, RVec3::new(1.0, 0.0, 0.0));
        let expected = RVec3::new(1.0, 0.0, 0.0) + to_rvec3(Vec3A::from(hs.initial_gravity));
        assert!((f.lines[0].to - expected).length() < 1e-5);
    }

    #[test]
    fn grid_drawing_outlines_the_simulation_bounds() {
        let hs = settings();
        let ds = HairDrawSettings {
            draw_rods: false,
            draw_initial_gravity: false,
            draw_grid_density: true,
            ..Default::default()
        };
        let f = record(&hs, &Affine3A::IDENTITY, &ds);
        // The bounds box; with no grid state read back there are no cells to mark.
        assert_eq!(f.lines.len(), 12);
        assert!(f.lines.iter().all(|l| l.color == Color::GREY));
    }
}
