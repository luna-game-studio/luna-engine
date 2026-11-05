//! Binary save and restore of shared settings (little endian; materials are not included).

use glam::{Mat4, Vec3};

use super::shared_settings::{
    DihedralBend, Edge, Face, InvBind, Lra, RodBendTwist, RodStretchShear, SkinWeight, Skinned,
    SoftBodySharedSettings, UpdateGroup, Vertex, Volume,
};
use crate::math::Quat;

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
    /// default material; `None` when the data is cut off or has bytes left over.
    // shortcut: indices are not checked against the vertex count; bad ones panic on use.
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
        r.0.is_empty().then_some(s)
    }
}
