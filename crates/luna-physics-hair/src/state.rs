//! Binary save and restore of `HairSettings` (everything but the GPU buffers), little endian.

use glam::{Mat4, Vec3, Vec4};
use luna_physics::geometry::AABox;

use crate::settings::*;

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn f32s(&mut self, v: &[f32]) {
        v.iter().for_each(|&f| self.f32(f));
    }
    fn len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn gradient(&mut self, g: &Gradient) {
        self.f32s(&[g.min, g.max, g.min_fraction, g.max_fraction]);
    }
}

struct In<'a>(&'a [u8]);

impl In<'_> {
    fn u32(&mut self) -> Option<u32> {
        let (head, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*head))
    }
    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }
    fn vec3(&mut self) -> Option<Vec3> {
        Some(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    fn vec4(&mut self) -> Option<Vec4> {
        Some(Vec4::new(
            self.f32()?,
            self.f32()?,
            self.f32()?,
            self.f32()?,
        ))
    }
    fn bool(&mut self) -> Option<bool> {
        self.u32().map(|v| v != 0)
    }
    fn gradient(&mut self) -> Option<Gradient> {
        Some(Gradient::new(
            self.f32()?,
            self.f32()?,
            self.f32()?,
            self.f32()?,
        ))
    }
    fn vec<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.u32()? as usize;
        // Every element takes at least 4 bytes, so a corrupt count fails instead of allocating
        if n > self.0.len() / 4 {
            return None;
        }
        (0..n).map(|_| item(self)).collect()
    }
}

impl HairSettings {
    /// Everything but the GPU buffers, in a form `restore_binary_state` reads back.
    pub fn save_binary_state(&self) -> Vec<u8> {
        let mut o = Out::default();
        o.len(self.sim_vertices.len());
        for v in &self.sim_vertices {
            o.f32s(&v.position.to_array());
            o.f32s(&[v.inv_mass, v.length, v.strand_fraction]);
            o.f32s(&v.bishop.to_array());
            o.f32s(&v.omega0.to_array());
        }
        o.len(self.sim_strands.len());
        for s in &self.sim_strands {
            o.u32(s.start_vtx);
            o.u32(s.end_vtx);
            o.u32(s.material_index);
        }
        o.len(self.render_vertices.len());
        for v in &self.render_vertices {
            o.f32s(&v.position.to_array());
            for inf in &v.influences {
                o.u32(inf.vertex_index);
                o.f32s(&inf.relative_position.to_array());
                o.f32(inf.weight);
            }
        }
        o.len(self.render_strands.len());
        for s in &self.render_strands {
            o.u32(s.start_vtx);
            o.u32(s.end_vtx);
        }
        o.len(self.scalp_vertices.len());
        self.scalp_vertices
            .iter()
            .for_each(|v| o.f32s(&v.to_array()));
        o.len(self.scalp_triangles.len());
        self.scalp_triangles
            .iter()
            .flatten()
            .for_each(|&i| o.u32(i));
        o.len(self.scalp_inverse_bind_pose.len());
        self.scalp_inverse_bind_pose
            .iter()
            .for_each(|m| o.f32s(&m.to_cols_array()));
        o.len(self.scalp_skin_weights.len());
        for w in &self.scalp_skin_weights {
            o.u32(w.joint_idx);
            o.f32(w.weight);
        }
        o.u32(self.scalp_num_skin_weights_per_vertex);
        o.u32(self.num_iterations_per_second);
        o.f32(self.max_delta_time);
        self.grid_size.iter().for_each(|&g| o.u32(g));
        o.f32s(&self.simulation_bounds_padding.to_array());
        o.f32s(&self.initial_gravity.to_array());
        o.len(self.materials.len());
        for m in &self.materials {
            o.u32(m.enable_collision as u32);
            o.u32(m.enable_lra as u32);
            o.f32s(&[
                m.linear_damping,
                m.angular_damping,
                m.max_linear_velocity,
                m.max_angular_velocity,
            ]);
            o.gradient(&m.gravity_factor);
            o.f32(m.friction);
            o.f32(m.bend_compliance);
            o.f32s(&m.bend_compliance_multiplier.to_array());
            o.f32(m.stretch_compliance);
            o.f32(m.inertia_multiplier);
            o.gradient(&m.hair_radius);
            o.gradient(&m.world_transform_influence);
            o.gradient(&m.grid_velocity_factor);
            o.f32(m.grid_density_force_factor);
            o.gradient(&m.global_pose);
            o.gradient(&m.skin_global_pose);
            o.f32(m.simulation_strands_fraction);
            o.f32(m.gravity_preload_factor);
        }
        o.len(self.skin_points.len());
        for p in &self.skin_points {
            o.u32(p.triangle_index);
            o.f32(p.u);
            o.f32(p.v);
            o.u32(p.to_bishop);
        }
        o.f32s(&Vec3::from(self.simulation_bounds.min).to_array());
        o.f32s(&Vec3::from(self.simulation_bounds.max).to_array());
        o.len(self.neutral_density.len());
        o.f32s(&self.neutral_density);
        o.f32(self.density_scale);
        o.u32(self.max_vertices_per_strand);
        o.0
    }

    /// Settings saved by `save_binary_state`; `None` for cut off or trailing data and for
    /// settings that fail `is_valid`. The result has no GPU buffers yet.
    pub fn restore_binary_state(data: &[u8]) -> Option<Self> {
        let mut i = In(data);
        let mut s = HairSettings {
            sim_vertices: i.vec(|i| {
                Some(SVertex {
                    position: i.vec3()?,
                    inv_mass: i.f32()?,
                    length: i.f32()?,
                    strand_fraction: i.f32()?,
                    bishop: i.vec4()?,
                    omega0: i.vec4()?,
                })
            })?,
            sim_strands: i.vec(|i| Some(SStrand::new(i.u32()?, i.u32()?, i.u32()?)))?,
            render_vertices: i.vec(|i| {
                let position = i.vec3()?;
                let mut influences = [SVertexInfluence::default(); NUM_SVERTEX_INFLUENCES];
                for inf in &mut influences {
                    *inf = SVertexInfluence {
                        vertex_index: i.u32()?,
                        relative_position: i.vec3()?,
                        weight: i.f32()?,
                    };
                }
                Some(RVertex {
                    position,
                    influences,
                })
            })?,
            render_strands: i.vec(|i| Some(RStrand::new(i.u32()?, i.u32()?)))?,
            scalp_vertices: i.vec(|i| i.vec3())?,
            scalp_triangles: i.vec(|i| Some([i.u32()?, i.u32()?, i.u32()?]))?,
            scalp_inverse_bind_pose: i.vec(|i| {
                let mut m = [0.0; 16];
                for c in &mut m {
                    *c = i.f32()?;
                }
                Some(Mat4::from_cols_array(&m))
            })?,
            scalp_skin_weights: i.vec(|i| {
                Some(SkinWeight {
                    joint_idx: i.u32()?,
                    weight: i.f32()?,
                })
            })?,
            ..HairSettings::default()
        };
        s.scalp_num_skin_weights_per_vertex = i.u32()?;
        s.num_iterations_per_second = i.u32()?;
        s.max_delta_time = i.f32()?;
        s.grid_size = [i.u32()?, i.u32()?, i.u32()?];
        s.simulation_bounds_padding = i.vec3()?;
        s.initial_gravity = i.vec3()?;
        s.materials = i.vec(|i| {
            Some(Material {
                enable_collision: i.bool()?,
                enable_lra: i.bool()?,
                linear_damping: i.f32()?,
                angular_damping: i.f32()?,
                max_linear_velocity: i.f32()?,
                max_angular_velocity: i.f32()?,
                gravity_factor: i.gradient()?,
                friction: i.f32()?,
                bend_compliance: i.f32()?,
                bend_compliance_multiplier: i.vec4()?,
                stretch_compliance: i.f32()?,
                inertia_multiplier: i.f32()?,
                hair_radius: i.gradient()?,
                world_transform_influence: i.gradient()?,
                grid_velocity_factor: i.gradient()?,
                grid_density_force_factor: i.f32()?,
                global_pose: i.gradient()?,
                skin_global_pose: i.gradient()?,
                simulation_strands_fraction: i.f32()?,
                gravity_preload_factor: i.f32()?,
            })
        })?;
        s.skin_points = i.vec(|i| {
            Some(SkinPoint {
                triangle_index: i.u32()?,
                u: i.f32()?,
                v: i.f32()?,
                to_bishop: i.u32()?,
            })
        })?;
        let (min, max) = (i.vec3()?, i.vec3()?);
        s.simulation_bounds = AABox::new(min.into(), max.into());
        s.neutral_density = i.vec(|i| i.f32())?;
        s.density_scale = i.f32()?;
        s.max_vertices_per_strand = i.u32()?;
        (i.0.is_empty() && s.is_valid()).then_some(s)
    }
}
