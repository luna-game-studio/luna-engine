use bytemuck::{Pod, Zeroable};

/// A Cluster as the GPU reads it from the cluster pool.
///
/// Spheres are `[center.x, center.y, center.z, radius]` in mesh space. A Cluster is drawn when its
/// group's `parent_error` is perceptible and its own `self_error` is not.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VgCluster {
    /// First vertex of this cluster in [`VgMesh::vertices`]; local triangle indices are relative to it.
    pub vertex_offset: u32,
    /// Byte offset of the first triangle in [`VgMesh::triangles`] (3 local `u8` indices per triangle).
    pub triangle_offset: u32,
    pub vertex_count: u8,
    pub triangle_count: u8,
    pub _reserved: [u8; 2],
    /// The Cluster Group this cluster belongs to.
    pub group: u32,
    /// Tight bounds of this cluster's triangles, for culling.
    pub cull_sphere: [f32; 4],
    /// LOD sphere of the group simplification that produced this cluster.
    pub self_lod_sphere: [f32; 4],
    /// Mesh-space error of this cluster against the source; 0 for source-resolution clusters.
    pub self_error: f32,
    /// Copy of the owning group's `parent_error`.
    pub parent_error: f32,
    pub _pad: [u32; 2],
}

/// A Cluster Group: clusters simplified together into the next coarser level.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VgGroup {
    /// Encloses the LOD spheres of all clusters in the group; used to project `parent_error`.
    pub lod_sphere: [f32; 4],
    /// Error of the group's simplified version; `f32::MAX` when the group is never simplified.
    pub parent_error: f32,
    /// The group's clusters are `clusters[first_cluster..first_cluster + cluster_count]`.
    pub first_cluster: u32,
    pub cluster_count: u32,
    /// DAG level the group was built at; 0 holds the source-resolution clusters.
    pub depth: u32,
}

/// A node of the BVH forest over groups, one tree per DAG level.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VgBvhNode {
    /// Encloses the LOD spheres of every group in the subtree.
    pub lod_sphere: [f32; 4],
    /// Largest `parent_error` in the subtree; a traversal skips the subtree when it is imperceptible.
    pub max_parent_error: f32,
    /// Internal node: children are `nodes[child_offset..child_offset + child_count]`.
    pub child_offset: u32,
    /// 0 for a leaf.
    pub child_count: u32,
    /// Leaf: the group it refers to; internal: `u32::MAX`.
    pub group: u32,
}

/// One cluster-local vertex.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VgVertex {
    pub position: [f32; 3],
    /// Octahedral normal, two snorm16 values as WGSL `unpack2x16snorm` reads them.
    pub normal_oct: u32,
    pub uv: [f32; 2],
}

/// Packs a unit normal into two snorm16 octahedral coordinates (x in the low half).
pub fn encode_oct_normal(n: [f32; 3]) -> u32 {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    let (x, y) = (n[0] / l1, n[1] / l1);
    let (x, y) = if n[2] < 0.0 {
        ((1.0 - y.abs()) * x.signum(), (1.0 - x.abs()) * y.signum())
    } else {
        (x, y)
    };
    let snorm = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16 as u32;
    snorm(x) | snorm(y) << 16
}

/// Inverse of [`encode_oct_normal`]; returns a unit vector.
pub fn decode_oct_normal(packed: u32) -> [f32; 3] {
    let unorm = |v: u32| (v as u16 as i16 as f32 / 32767.0).max(-1.0);
    let (x, y) = (unorm(packed), unorm(packed >> 16));
    let z = 1.0 - x.abs() - y.abs();
    let (x, y) = if z < 0.0 {
        ((1.0 - y.abs()) * x.signum(), (1.0 - x.abs()) * y.signum())
    } else {
        (x, y)
    };
    let len = (x * x + y * y + z * z).sqrt();
    [x / len, y / len, z / len]
}

/// A virtual geometry mesh: the cluster LOD DAG plus its vertex and triangle pools.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VgMesh {
    pub clusters: Vec<VgCluster>,
    pub groups: Vec<VgGroup>,
    /// BVH forest; `nodes[0..level_count]` are the roots of the per-level trees.
    pub nodes: Vec<VgBvhNode>,
    pub level_count: u32,
    pub vertices: Vec<VgVertex>,
    /// Local triangle indices, 3 bytes per triangle, padded to a multiple of 4 bytes.
    pub triangles: Vec<u8>,
}

// shortcut: sections are written in native byte order, which is little-endian on every target we ship; byte-swap here if a big-endian target appears.
#[cfg(target_endian = "big")]
compile_error!("luna-vgeo serialization assumes a little-endian target");

const MAGIC: [u8; 4] = *b"LVGM";
const VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Header {
    magic: [u8; 4],
    version: u32,
    level_count: u32,
    cluster_count: u32,
    group_count: u32,
    node_count: u32,
    vertex_count: u32,
    triangle_bytes: u32,
}

/// Why bytes could not be read as a [`VgMesh`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VgError {
    BadMagic,
    UnsupportedVersion(u32),
    Truncated,
    /// A cluster, group or node refers outside the data it indexes.
    OutOfRange(&'static str),
}

impl std::fmt::Display for VgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VgError::BadMagic => write!(f, "not a virtual geometry mesh (bad magic)"),
            VgError::UnsupportedVersion(v) => {
                write!(f, "unsupported virtual geometry mesh version {v}")
            }
            VgError::Truncated => write!(f, "virtual geometry mesh is truncated"),
            VgError::OutOfRange(what) => {
                write!(f, "virtual geometry mesh has an out-of-range {what}")
            }
        }
    }
}

impl std::error::Error for VgError {}

impl VgMesh {
    /// Serializes as a versioned header followed by the clusters, groups, nodes, vertices and
    /// triangles sections, little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let header = Header {
            magic: MAGIC,
            version: VERSION,
            level_count: self.level_count,
            cluster_count: self.clusters.len() as u32,
            group_count: self.groups.len() as u32,
            node_count: self.nodes.len() as u32,
            vertex_count: self.vertices.len() as u32,
            triangle_bytes: self.triangles.len() as u32,
        };
        [
            bytemuck::bytes_of(&header),
            bytemuck::cast_slice(&self.clusters),
            bytemuck::cast_slice(&self.groups),
            bytemuck::cast_slice(&self.nodes),
            bytemuck::cast_slice(&self.vertices),
            &self.triangles,
        ]
        .concat()
    }

    /// Reads bytes written by [`VgMesh::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<VgMesh, VgError> {
        let mut rest = bytes;
        let header: Header = read_section(&mut rest, 1)?[0];
        if header.magic != MAGIC {
            return Err(VgError::BadMagic);
        }
        if header.version != VERSION {
            return Err(VgError::UnsupportedVersion(header.version));
        }
        let mesh = VgMesh {
            clusters: read_section(&mut rest, header.cluster_count)?,
            groups: read_section(&mut rest, header.group_count)?,
            nodes: read_section(&mut rest, header.node_count)?,
            level_count: header.level_count,
            vertices: read_section(&mut rest, header.vertex_count)?,
            triangles: read_section(&mut rest, header.triangle_bytes)?,
        };
        mesh.check_references()?;
        Ok(mesh)
    }

    /// Ensures every offset and index stays inside the pool it points into, so shaders never read out of bounds.
    fn check_references(&self) -> Result<(), VgError> {
        let fits = |start: u32, count: u64, len: usize| u64::from(start) + count <= len as u64;
        for c in &self.clusters {
            let tri_bytes = 3 * u64::from(c.triangle_count);
            if !fits(c.vertex_offset, c.vertex_count.into(), self.vertices.len()) {
                return Err(VgError::OutOfRange("cluster vertex range"));
            }
            if !fits(c.triangle_offset, tri_bytes, self.triangles.len()) {
                return Err(VgError::OutOfRange("cluster triangle range"));
            }
            let start = c.triangle_offset as usize;
            if self.triangles[start..start + tri_bytes as usize]
                .iter()
                .any(|&i| i >= c.vertex_count)
            {
                return Err(VgError::OutOfRange("triangle index"));
            }
            if c.group as usize >= self.groups.len() {
                return Err(VgError::OutOfRange("cluster group"));
            }
        }
        for g in &self.groups {
            if !fits(g.first_cluster, g.cluster_count.into(), self.clusters.len()) {
                return Err(VgError::OutOfRange("group cluster range"));
            }
        }
        if self.level_count as usize > self.nodes.len() {
            return Err(VgError::OutOfRange("level count"));
        }
        for n in &self.nodes {
            let ok = if n.child_count == 0 {
                (n.group as usize) < self.groups.len()
            } else {
                fits(n.child_offset, n.child_count.into(), self.nodes.len())
            };
            if !ok {
                return Err(VgError::OutOfRange("BVH node"));
            }
        }
        Ok(())
    }
}

/// Copies `count` items off the front of `bytes` into an aligned vector.
fn read_section<T: Pod>(bytes: &mut &[u8], count: u32) -> Result<Vec<T>, VgError> {
    let len = (count as usize)
        .checked_mul(size_of::<T>())
        .filter(|&len| len <= bytes.len())
        .ok_or(VgError::Truncated)?;
    let mut items = vec![T::zeroed(); count as usize];
    bytemuck::cast_slice_mut(&mut items).copy_from_slice(&bytes[..len]);
    *bytes = &bytes[len..];
    Ok(items)
}
