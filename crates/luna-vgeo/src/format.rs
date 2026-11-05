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
    /// Material slot of every triangle in the cluster; an instance's materials are indexed by it.
    pub material: u8,
    pub _reserved: u8,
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
    /// Normal cone as snorm8 (value / 127): axis xyz, then the cutoff; see
    /// [`VgCluster::faces_away_from`].
    pub cone: [i8; 4],
    pub _pad: u32,
}

impl VgCluster {
    /// Whether every triangle faces away from a mesh-space `eye` (backfacing), by the normal cone
    /// around `cull_sphere`. Written as the cull shader evaluates it. Facing is preserved by any
    /// invertible affine map, so instances test their eye transformed into mesh space.
    pub fn faces_away_from(&self, eye: [f32; 3]) -> bool {
        let snorm = |v: i8| (f32::from(v) / 127.0).max(-1.0);
        let [x, y, z, cutoff] = self.cone.map(snorm);
        let s = self.cull_sphere;
        let d = [s[0] - eye[0], s[1] - eye[1], s[2] - eye[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        d[0] * x + d[1] * y + d[2] * z >= cutoff * len + s[3]
    }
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

/// One cluster-local vertex, quantized by the mesh's [`VgQuantization`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VgVertex {
    /// unorm16 position inside the mesh's position bounds, as WGSL `unpack2x16unorm` reads it.
    pub position: [u16; 3],
    pub _pad: u16,
    /// Octahedral normal, two snorm16 values as WGSL `unpack2x16snorm` reads them.
    pub normal_oct: u32,
    /// unorm16 texture coordinates inside the mesh's UV bounds.
    pub uv: [u16; 2],
}

/// The bounds a mesh's vertex positions and texture coordinates are quantized in: a value is
/// `min + extent * q / 65535` for its 16-bit `q`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VgQuantization {
    pub position_min: [f32; 3],
    pub position_extent: [f32; 3],
    pub uv_min: [f32; 2],
    pub uv_extent: [f32; 2],
}

fn bounds<const N: usize>(values: &[[f32; N]]) -> ([f32; N], [f32; N]) {
    let mut lo = [f32::INFINITY; N];
    let mut hi = [f32::NEG_INFINITY; N];
    for v in values {
        for k in 0..N {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    if values.is_empty() {
        return ([0.0; N], [0.0; N]);
    }
    (lo, std::array::from_fn(|k| hi[k] - lo[k]))
}

fn quantize<const N: usize>(v: [f32; N], min: [f32; N], extent: [f32; N]) -> [u16; N] {
    std::array::from_fn(|k| {
        let t = if extent[k] > 0.0 {
            (v[k] - min[k]) / extent[k]
        } else {
            0.0
        };
        (t.clamp(0.0, 1.0) * 65535.0).round() as u16
    })
}

fn dequantize<const N: usize>(q: [u16; N], min: [f32; N], extent: [f32; N]) -> [f32; N] {
    std::array::from_fn(|k| min[k] + extent[k] * (f32::from(q[k]) / 65535.0))
}

impl VgQuantization {
    /// The tightest bounds around `positions` and `uvs`.
    pub fn covering(positions: &[[f32; 3]], uvs: &[[f32; 2]]) -> Self {
        let (position_min, position_extent) = bounds(positions);
        let (uv_min, uv_extent) = bounds(uvs);
        VgQuantization {
            position_min,
            position_extent,
            uv_min,
            uv_extent,
        }
    }

    pub fn quantize_position(&self, p: [f32; 3]) -> [u16; 3] {
        quantize(p, self.position_min, self.position_extent)
    }

    pub fn quantize_uv(&self, uv: [f32; 2]) -> [u16; 2] {
        quantize(uv, self.uv_min, self.uv_extent)
    }

    /// The mesh-space position of `v`, as the shaders decode it.
    pub fn position(&self, v: &VgVertex) -> [f32; 3] {
        dequantize(v.position, self.position_min, self.position_extent)
    }

    pub fn uv(&self, v: &VgVertex) -> [f32; 2] {
        dequantize(v.uv, self.uv_min, self.uv_extent)
    }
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
    /// How `vertices` decode to positions and texture coordinates.
    pub quantization: VgQuantization,
    pub vertices: Vec<VgVertex>,
    /// Local triangle indices, 3 bytes per triangle, padded to a multiple of 4 bytes.
    pub triangles: Vec<u8>,
}

// shortcut: sections are written in native byte order, which is little-endian on every target we ship; byte-swap here if a big-endian target appears.
#[cfg(target_endian = "big")]
compile_error!("luna-vgeo serialization assumes a little-endian target");

const MAGIC: [u8; 4] = *b"LVGM";
const VERSION: u32 = 2;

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
    quantization: VgQuantization,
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
    /// Serializes as a versioned header (with the quantization bounds) followed by the clusters, groups, nodes, vertices and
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
            quantization: self.quantization,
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
            quantization: header.quantization,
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
