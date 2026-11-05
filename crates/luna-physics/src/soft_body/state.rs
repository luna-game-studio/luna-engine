//! Binary save and restore of shared settings (little endian; materials are not included).

use glam::{Mat4, Vec3};

use super::shared_settings::{
    DihedralBend, Edge, Face, InvBind, Lra, RodBendTwist, RodStretchShear, SkinWeight, Skinned,
    SoftBodySharedSettings, UpdateGroup, Vertex, Volume, ZERO_QUAT,
};
use crate::math::{PI, Quat};
use crate::serialize::{MAX_RESTORED_EXTENT, fits};

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn floats(&mut self, v: &[f32]) {
        v.iter().for_each(|&f| self.f32(f));
    }
    fn u32s(&mut self, v: &[u32]) {
        v.iter().for_each(|&u| self.u32(u));
    }
    fn list<T>(&mut self, items: &[T], mut f: impl FnMut(&mut Self, &T)) {
        self.u32(items.len() as u32);
        items.iter().for_each(|item| f(self, item));
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u32(&mut self) -> Option<u32> {
        let (head, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*head))
    }
    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }
    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for f in &mut out {
            *f = self.f32()?;
        }
        Some(out)
    }
    fn u32s<const N: usize>(&mut self) -> Option<[u32; N]> {
        let mut out = [0; N];
        for u in &mut out {
            *u = self.u32()?;
        }
        Some(out)
    }
    fn list<T>(&mut self, mut f: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.u32()? as usize;
        // Every element takes at least 4 bytes, which bounds what corrupt data can allocate.
        if n > self.0.len() / 4 {
            return None;
        }
        (0..n).map(|_| f(self)).collect()
    }
}

impl SoftBodySharedSettings {
    /// Serializes everything but the materials (including the update groups, so a restored
    /// copy simulates identically).
    pub fn save_binary_state(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.list(&self.vertices, |w, v| {
            w.floats(&v.position.to_array());
            w.floats(&v.velocity.to_array());
            w.f32(v.inv_mass);
        });
        w.list(&self.faces, |w, f| {
            w.u32s(&f.vertex);
            w.u32(f.material_index);
        });
        w.list(&self.edge_constraints, |w, e| {
            w.u32s(&e.vertex);
            w.floats(&[e.rest_length, e.compliance]);
        });
        w.list(&self.dihedral_bend_constraints, |w, b| {
            w.u32s(&b.vertex);
            w.floats(&[b.compliance, b.initial_angle]);
        });
        w.list(&self.volume_constraints, |w, v| {
            w.u32s(&v.vertex);
            w.floats(&[v.six_rest_volume, v.compliance]);
        });
        w.list(&self.skinned_constraints, |w, s| {
            w.u32(s.vertex);
            for sw in &s.weights {
                w.u32(sw.inv_bind_index);
                w.f32(sw.weight);
            }
            w.floats(&[s.max_distance, s.back_stop_distance, s.back_stop_radius]);
            w.u32(s.normal_info);
        });
        w.list(&self.skinned_constraint_normals, |w, &n| w.u32(n));
        w.list(&self.lra_constraints, |w, l| {
            w.u32s(&l.vertex);
            w.f32(l.max_distance);
        });
        w.list(&self.update_groups, |w, g| {
            w.u32s(&[
                g.edge_end,
                g.lra_end,
                g.rod_stretch_shear_end,
                g.rod_bend_twist_end,
                g.dihedral_bend_end,
                g.volume_end,
                g.skinned_end,
            ]);
        });
        w.list(&self.rod_stretch_shear_constraints, |w, r| {
            w.u32s(&r.vertex);
            w.floats(&[r.length, r.inv_mass, r.compliance]);
            w.floats(&r.bishop.to_array());
        });
        w.list(&self.rod_bend_twist_constraints, |w, r| {
            w.u32s(&r.rod);
            w.f32(r.compliance);
            w.floats(&r.omega0.to_array());
        });
        w.list(&self.inv_bind_matrices, |w, i| {
            w.u32(i.joint_index);
            w.floats(&i.inv_bind.to_cols_array());
        });
        w.0
    }

    /// Restores settings written by [`save_binary_state`](Self::save_binary_state), with the
    /// default material; `None` when the data is cut off, has bytes left over or is not valid
    /// apart from the face materials (see [`is_valid`](Self::is_valid)).
    pub fn restore_binary_state(data: &[u8]) -> Option<Self> {
        let mut r = Reader(data);
        let mut s = Self::default();
        s.vertices = r.list(|r| {
            Some(Vertex {
                position: Vec3::from_array(r.floats()?),
                velocity: Vec3::from_array(r.floats()?),
                inv_mass: r.f32()?,
            })
        })?;
        s.faces = r.list(|r| {
            Some(Face {
                vertex: r.u32s()?,
                material_index: r.u32()?,
            })
        })?;
        s.edge_constraints = r.list(|r| {
            let vertex = r.u32s()?;
            let [rest_length, compliance] = r.floats()?;
            Some(Edge {
                vertex,
                rest_length,
                compliance,
            })
        })?;
        s.dihedral_bend_constraints = r.list(|r| {
            let vertex = r.u32s()?;
            let [compliance, initial_angle] = r.floats()?;
            Some(DihedralBend {
                vertex,
                compliance,
                initial_angle,
            })
        })?;
        s.volume_constraints = r.list(|r| {
            let vertex = r.u32s()?;
            let [six_rest_volume, compliance] = r.floats()?;
            Some(Volume {
                vertex,
                six_rest_volume,
                compliance,
            })
        })?;
        s.skinned_constraints = r.list(|r| {
            let vertex = r.u32()?;
            let mut weights = [SkinWeight::default(); Skinned::MAX_SKIN_WEIGHTS];
            for w in &mut weights {
                w.inv_bind_index = r.u32()?;
                w.weight = r.f32()?;
            }
            let [max_distance, back_stop_distance, back_stop_radius] = r.floats()?;
            Some(Skinned {
                vertex,
                weights,
                max_distance,
                back_stop_distance,
                back_stop_radius,
                normal_info: r.u32()?,
            })
        })?;
        s.skinned_constraint_normals = r.list(Reader::u32)?;
        s.lra_constraints = r.list(|r| {
            Some(Lra {
                vertex: r.u32s()?,
                max_distance: r.f32()?,
            })
        })?;
        s.update_groups = r.list(|r| {
            let [
                edge_end,
                lra_end,
                rod_stretch_shear_end,
                rod_bend_twist_end,
                dihedral_bend_end,
                volume_end,
                skinned_end,
            ] = r.u32s()?;
            Some(UpdateGroup {
                edge_end,
                lra_end,
                rod_stretch_shear_end,
                rod_bend_twist_end,
                dihedral_bend_end,
                volume_end,
                skinned_end,
            })
        })?;
        s.rod_stretch_shear_constraints = r.list(|r| {
            let vertex = r.u32s()?;
            let [length, inv_mass, compliance] = r.floats()?;
            Some(RodStretchShear {
                vertex,
                length,
                inv_mass,
                compliance,
                bishop: Quat::from_array(r.floats()?),
            })
        })?;
        s.rod_bend_twist_constraints = r.list(|r| {
            Some(RodBendTwist {
                rod: r.u32s()?,
                compliance: r.f32()?,
                omega0: Quat::from_array(r.floats()?),
            })
        })?;
        s.inv_bind_matrices = r.list(|r| {
            Some(InvBind {
                joint_index: r.u32()?,
                inv_bind: Mat4::from_cols_array(&r.floats()?),
            })
        })?;
        (r.0.is_empty() && s.is_valid_without_materials()).then_some(s)
    }

    /// True when a soft body can be made from these settings: at least one vertex, every
    /// vertex, face, constraint, rod, inverse bind matrix and material index in range, update
    /// groups that end in order within their constraints, and finite values.
    pub fn is_valid(&self) -> bool {
        self.is_valid_without_materials()
            && self
                .faces
                .iter()
                .all(|f| (f.material_index as usize) < self.materials.len())
    }

    fn is_valid_without_materials(&self) -> bool {
        let n = self.vertices.len() as u64;
        let v = |i: &u32| u64::from(*i) < n;
        let finite = |f: &f32| f.is_finite();
        let length = |f: &f32| (0.0..=MAX_RESTORED_EXTENT).contains(f);
        let compliance = |f: &f32| finite(f) && *f >= 0.0;
        // Masses between 1e-9 and 1e9 kg keep the solver's impulses finite.
        let inv_mass = |f: f32| f == 0.0 || (1.0e-9..=1.0e9).contains(&f);
        // Six times a rest volume larger than the vertices' bounding box (with room to spare)
        // makes the volume constraints push the vertices apart without bound.
        let (lo, hi) = self.vertices.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), x| (lo.min(x.position), hi.max(x.position)),
        );
        let max_six_volume = 48.0 * (hi - lo).length().powi(3);
        let num_rods = self.rod_stretch_shear_constraints.len() as u64;
        let num_faces = self.faces.len() as u64;
        let mut ends = [0u32; 7];
        let lens = [
            self.edge_constraints.len(),
            self.lra_constraints.len(),
            self.rod_stretch_shear_constraints.len(),
            self.rod_bend_twist_constraints.len(),
            self.dihedral_bend_constraints.len(),
            self.volume_constraints.len(),
            self.skinned_constraints.len(),
        ];
        n > 0
            && self.vertices.iter().all(|x| {
                fits(x.position.into())
                    && x.velocity.length_squared().is_finite()
                    && inv_mass(x.inv_mass)
            })
            && self.faces.iter().all(|f| f.vertex.iter().all(v))
            && self.edge_constraints.iter().all(|c| {
                c.vertex.iter().all(v) && length(&c.rest_length) && compliance(&c.compliance)
            })
            && self.dihedral_bend_constraints.iter().all(|c| {
                c.vertex.iter().all(v)
                    && compliance(&c.compliance)
                    && (-PI..=PI).contains(&c.initial_angle)
            })
            && self.volume_constraints.iter().all(|c| {
                c.vertex.iter().all(v)
                    && c.six_rest_volume.abs() <= max_six_volume
                    && compliance(&c.compliance)
            })
            && self.skinned_constraints.iter().all(|c| {
                let normals = (c.normal_info & 0xff_ffff) as usize..;
                let num_normals = (c.normal_info >> 24) as usize;
                v(&c.vertex)
                    && c.weights.iter().all(|w| {
                        w.weight.is_finite()
                            && (w.weight == 0.0
                                || (w.inv_bind_index as usize) < self.inv_bind_matrices.len())
                    })
                    && [c.max_distance, c.back_stop_distance, c.back_stop_radius]
                        .iter()
                        .all(|f| !f.is_nan())
                    && self
                        .skinned_constraint_normals
                        .get(normals)
                        .is_some_and(|f| f.len() >= num_normals)
            })
            && self
                .skinned_constraint_normals
                .iter()
                .all(|&f| u64::from(f) < num_faces)
            && self
                .lra_constraints
                .iter()
                .all(|c| c.vertex.iter().all(v) && c.max_distance >= 0.0)
            && self.rod_stretch_shear_constraints.iter().all(|c| {
                c.vertex.iter().all(v)
                    // A rod has a length to frame.
                    && self.vertices[c.vertex[0] as usize].position
                        != self.vertices[c.vertex[1] as usize].position
                    && length(&c.length)
                    && inv_mass(c.inv_mass)
                    && compliance(&c.compliance)
                    // A zero frame is one still to be calculated.
                    && (c.bishop == ZERO_QUAT || c.bishop.is_normalized())
            })
            && self.rod_bend_twist_constraints.iter().all(|c| {
                c.rod.iter().all(|&r| u64::from(r) < num_rods)
                    && c.rod[0] != c.rod[1]
                    && finite(&c.compliance)
                    && c.omega0.is_finite()
            })
            && self
                .inv_bind_matrices
                .iter()
                .all(|b| b.inv_bind.is_finite())
            && self.update_groups.iter().all(|g| {
                let group = [
                    g.edge_end,
                    g.lra_end,
                    g.rod_stretch_shear_end,
                    g.rod_bend_twist_end,
                    g.dihedral_bend_end,
                    g.volume_end,
                    g.skinned_end,
                ];
                let in_order = (0..7).all(|i| ends[i] <= group[i] && group[i] as usize <= lens[i]);
                ends = group;
                in_order
            })
    }
}
