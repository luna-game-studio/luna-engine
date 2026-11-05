//! The packed byte layout of a mesh: a 4-ary tree of half float boxes over blocks of indexed
//! triangles whose vertices are quantized to 21 bits per axis.
//!
//! ```text
//! node header (32 B): root bounds (f32), root properties, triangle block id bits
//! triangle header (24 B): vertex offset and scale (f32)
//! nodes (64 B): 4 child boxes as half floats (rounded outwards), 4 child properties
//! triangle blocks: 4 B header (offset to the vertices, user data present),
//!                  per 4 triangles 16 B (3 x 4 vertex indices of 8 bits, 4 flags),
//!                  optional 4 B user data per triangle
//! vertices (8 B): x | y << 21 and z | (y >> 11) << 21
//! ```
//!
//! A child property is `triangle count << 28 | byte offset >> 2`; count 0 is a node, 15 an unused
//! slot. Triangle flags hold the material index (bits 0..5) and active edges (bits 5..8).

use crate::geometry::aabox4::Bounds4;
use crate::geometry::half_float::{HALF_FLT_MAX, Rounding, from_f32, to_f32};
use crate::geometry::{AABox, IndexedTriangle};
use crate::math::{Vec3, Vec3A, Vec4};

use super::tree_builder::{Node, Tree};

pub(super) const NODE_HEADER_SIZE: usize = 32;
pub(super) const TRIANGLE_HEADER_SIZE: usize = 24;
const NODE_SIZE: usize = 64;
const TRIANGLE_BLOCK_HEADER_SIZE: usize = 4;
const TRIANGLE_BLOCK_SIZE: usize = 16;
const VERTEX_SIZE: usize = 8;

pub(super) const TRIANGLE_COUNT_SHIFT: u32 = 28;
pub(super) const TRIANGLE_COUNT_MASK: u32 = 0xf;
pub(super) const OFFSET_MASK: u32 = (1 << 28) - 1;
const OFFSET_NON_SIGNIFICANT_BITS: u32 = 2;

const COMPONENT_BITS: u32 = 21;
const COMPONENT_MASK: u32 = (1 << COMPONENT_BITS) - 1;
const OFFSET_TO_VERTICES_BITS: u32 = 29;
const OFFSET_TO_VERTICES_MASK: u32 = (1 << OFFSET_TO_VERTICES_BITS) - 1;

/// Bits of a triangle index inside its block in a sub shape id.
pub(super) const NUM_TRIANGLE_BITS: u32 = 3;
/// Most triangles a leaf can hold.
pub const MAX_TRIANGLES_PER_LEAF: u32 = 1 << NUM_TRIANGLE_BITS;

pub(super) fn read_u32(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap())
}

fn read_f32x3(buf: &[u8], offset: usize) -> Vec3A {
    let f = |i: usize| f32::from_bits(read_u32(buf, offset + 4 * i));
    Vec3A::new(f(0), f(1), f(2))
}

fn write_u32(buf: &mut [u8], offset: usize, v: u32) {
    buf[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
}

fn push_f32x3(buf: &mut Vec<u8>, v: Vec3A) {
    for c in v.to_array() {
        buf.extend_from_slice(&c.to_le_bytes());
    }
}

/// Root of the tree as stored in the node header.
pub(super) struct Header {
    pub root_bounds: AABox,
    pub root_properties: u32,
    pub block_id_bits: u32,
}

pub(super) fn header(tree: &[u8]) -> Header {
    Header {
        root_bounds: AABox::new(read_f32x3(tree, 0), read_f32x3(tree, 12)),
        root_properties: read_u32(tree, 24),
        block_id_bits: u32::from(tree[28]),
    }
}

/// Byte offset of the node or triangle block a child property points at.
pub(super) fn property_offset(properties: u32) -> usize {
    ((properties & OFFSET_MASK) as usize) << OFFSET_NON_SIGNIFICANT_BITS
}

/// Byte offset of the triangle block with id `block_id`.
pub(super) fn block_offset(block_id: u32) -> usize {
    (block_id as usize) << OFFSET_NON_SIGNIFICANT_BITS
}

/// Child boxes and properties of the node at `offset`.
pub(super) fn node(tree: &[u8], offset: usize) -> (Bounds4, [u32; 4]) {
    let half = |i: usize| {
        to_f32(u16::from_le_bytes([
            tree[offset + 2 * i],
            tree[offset + 2 * i + 1],
        ]))
    };
    let axis = |a: usize| {
        Vec4::new(
            half(4 * a),
            half(4 * a + 1),
            half(4 * a + 2),
            half(4 * a + 3),
        )
    };
    let bounds = Bounds4 {
        min_x: axis(0),
        min_y: axis(1),
        min_z: axis(2),
        max_x: axis(3),
        max_y: axis(4),
        max_z: axis(5),
    };
    let properties = [0, 1, 2, 3].map(|i| read_u32(tree, offset + 48 + 4 * i));
    (bounds, properties)
}

/// Decodes triangle blocks.
pub(super) struct TriangleDecoder<'a> {
    tree: &'a [u8],
    offset: Vec3A,
    scale: Vec3A,
}

impl<'a> TriangleDecoder<'a> {
    pub fn new(tree: &'a [u8]) -> Self {
        Self {
            tree,
            offset: read_f32x3(tree, NODE_HEADER_SIZE),
            scale: read_f32x3(tree, NODE_HEADER_SIZE + 12),
        }
    }

    fn vertex(&self, vertices: usize, index: u8) -> Vec3A {
        let at = vertices + VERTEX_SIZE * index as usize;
        let (xy, zy) = (read_u32(self.tree, at), read_u32(self.tree, at + 4));
        let x = xy & COMPONENT_MASK;
        let y = (xy >> COMPONENT_BITS) | ((zy >> COMPONENT_BITS) << (32 - COMPONENT_BITS));
        let z = zy & COMPONENT_MASK;
        Vec3A::new(x as f32, y as f32, z as f32) * self.scale + self.offset
    }

    /// Vertices of triangle `index` of the block at `block`.
    pub fn triangle(&self, block: usize, index: u32) -> [Vec3A; 3] {
        let header = read_u32(self.tree, block);
        let vertices = block + (((header & OFFSET_TO_VERTICES_MASK) as usize) << 2);
        let quad = block + TRIANGLE_BLOCK_HEADER_SIZE + TRIANGLE_BLOCK_SIZE * (index as usize >> 2);
        let i = index as usize & 3;
        [0, 1, 2].map(|v| self.vertex(vertices, self.tree[quad + 4 * v + i]))
    }

    /// Material index and active edge flags of triangle `index`.
    pub fn flags(&self, block: usize, index: u32) -> u8 {
        let quad = block + TRIANGLE_BLOCK_HEADER_SIZE + TRIANGLE_BLOCK_SIZE * (index as usize >> 2);
        self.tree[quad + 12 + (index as usize & 3)]
    }

    /// User data of triangle `index`, 0 when the mesh stores none.
    pub fn user_data(&self, block: usize, index: u32) -> u32 {
        let blocks_to_user_data = read_u32(self.tree, block) >> OFFSET_TO_VERTICES_BITS;
        if blocks_to_user_data == 0 {
            return 0;
        }
        let at = block
            + TRIANGLE_BLOCK_HEADER_SIZE
            + TRIANGLE_BLOCK_SIZE * blocks_to_user_data as usize
            + 4 * index as usize;
        read_u32(self.tree, at)
    }
}

/// The triangle blocks (byte offset and triangle count) of a tree the walks can follow, or
/// `None` when the tree is corrupt: a header value that is not finite, a node, triangle,
/// vertex or user data outside the buffer, a node reached twice, more triangles in a block than
/// a sub shape id holds, a block id beyond the header's bits, or a tree deeper than the walk's
/// stack (`stack_size` entries, each level leaving at most 3 more).
pub(super) fn triangle_blocks(tree: &[u8], stack_size: usize) -> Option<Vec<(usize, u32)>> {
    if tree.len() < NODE_HEADER_SIZE + TRIANGLE_HEADER_SIZE {
        return None;
    }
    let h = header(tree);
    let decoder = TriangleDecoder::new(tree);
    let finite = [
        h.root_bounds.min,
        h.root_bounds.max,
        decoder.offset,
        decoder.scale,
    ];
    if !finite.iter().all(|v| v.is_finite()) || h.block_id_bits > 32 {
        return None;
    }
    let max_depth = (stack_size - 5) / 3;
    let fits =
        |offset: usize, size: usize| offset.checked_add(size).is_some_and(|e| e <= tree.len());
    let mut used_nodes = std::collections::HashSet::new();
    let mut blocks = Vec::new();
    let mut stack = vec![(h.root_properties, 0)];
    while let Some((properties, depth)) = stack.pop() {
        let count = properties >> TRIANGLE_COUNT_SHIFT;
        let offset = property_offset(properties);
        if count == TRIANGLE_COUNT_MASK {
            continue;
        }
        if count == 0 {
            if depth > max_depth || !fits(offset, NODE_SIZE) || !used_nodes.insert(offset) {
                return None;
            }
            stack.extend(node(tree, offset).1.map(|p| (p, depth + 1)));
            continue;
        }
        let block_id = properties & OFFSET_MASK;
        if count > MAX_TRIANGLES_PER_LEAF
            || u64::from(block_id) >= 1u64 << h.block_id_bits
            || !fits(offset, leaf_size(count, false))
        {
            return None;
        }
        let block_header = read_u32(tree, offset);
        let vertices = offset + (((block_header & OFFSET_TO_VERTICES_MASK) as usize) << 2);
        for index in 0..count as usize {
            let quad = offset + TRIANGLE_BLOCK_HEADER_SIZE + TRIANGLE_BLOCK_SIZE * (index >> 2);
            for v in 0..3 {
                let vertex = tree[quad + 4 * v + (index & 3)] as usize;
                if !fits(vertices + VERTEX_SIZE * vertex, VERTEX_SIZE) {
                    return None;
                }
            }
        }
        let blocks_to_user_data = (block_header >> OFFSET_TO_VERTICES_BITS) as usize;
        if blocks_to_user_data != 0
            && !fits(
                offset + TRIANGLE_BLOCK_HEADER_SIZE + TRIANGLE_BLOCK_SIZE * blocks_to_user_data,
                4 * count as usize,
            )
        {
            return None;
        }
        blocks.push((offset, count));
    }
    Some(blocks)
}

/// Quantization of the vertices the triangles use, to reject triangles that would collapse.
pub(super) struct Quantizer {
    min: Vec3A,
    compress_scale: Vec3A,
}

impl Quantizer {
    pub fn new(vertices: &[Vec3], triangles: &[IndexedTriangle]) -> Self {
        let mut bounds = AABox::EMPTY;
        for t in triangles {
            for &i in &t.idx {
                if let Some(&p) = vertices.get(i as usize) {
                    bounds.encapsulate(p.into());
                }
            }
        }
        Self::from_bounds(&bounds)
    }

    fn from_bounds(bounds: &AABox) -> Self {
        Self {
            min: bounds.min,
            compress_scale: Vec3A::splat(COMPONENT_MASK as f32)
                / bounds.size().max(Vec3A::splat(1.0e-20)),
        }
    }

    fn quantize(&self, v: Vec3) -> [u32; 3] {
        let c = (Vec3A::from(v) - self.min) * self.compress_scale + Vec3A::splat(0.5);
        [c.x as u32, c.y as u32, c.z as u32]
    }

    /// True when two vertices of the triangle quantize to the same point.
    pub fn is_degenerate(&self, vertices: &[Vec3], t: &IndexedTriangle) -> bool {
        let [a, b, c] = t.idx.map(|i| self.quantize(vertices[i as usize]));
        a == b || b == c || a == c
    }
}

fn padded_count(n: u32) -> usize {
    n.next_multiple_of(4) as usize
}

fn leaf_size(num_triangles: u32, store_user_data: bool) -> usize {
    TRIANGLE_BLOCK_HEADER_SIZE
        + padded_count(num_triangles) / 4 * TRIANGLE_BLOCK_SIZE
        + if store_user_data {
            4 * num_triangles as usize
        } else {
            0
        }
}

struct NodeData<'a> {
    node: &'a Node,
    node_start: usize,
    triangle_start: usize,
    child_node_start: [usize; 4],
    child_triangles_start: [usize; 4],
    num_children: usize,
    parent: Option<(usize, usize)>,
}

/// Packs the tree into the byte layout described in the module documentation.
pub(super) fn encode(
    vertices: &[Vec3],
    tree: &Tree,
    store_user_data: bool,
) -> Result<Vec<u8>, &'static str> {
    let root = &tree.nodes[0];
    let mut children = Vec::with_capacity(4);

    // Triangle blocks point forward to the vertices, so first find where those start.
    let mut vertices_start = NODE_HEADER_SIZE + TRIANGLE_HEADER_SIZE;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.has_children() {
            vertices_start += NODE_SIZE;
            node.n_children(&tree.nodes, 4, &mut children);
            stack.extend_from_slice(&children);
        } else {
            vertices_start += leaf_size(node.num_triangles, store_user_data);
        }
    }

    let mut buf = vec![0u8; NODE_HEADER_SIZE + TRIANGLE_HEADER_SIZE];
    let mut packer = TrianglePacker {
        vertex_map: vec![u32::MAX; vertices.len()],
        out_vertices: Vec::new(),
        vertices_start,
    };
    let mut list = vec![NodeData {
        node: root,
        node_start: usize::MAX,
        triangle_start: usize::MAX,
        child_node_start: [usize::MAX; 4],
        child_triangles_start: [usize::MAX; 4],
        num_children: 0,
        parent: None,
    }];
    // Depth first, left child first, with all triangle blocks after all nodes.
    let (mut to_process, mut to_process_triangles) = (vec![0usize], Vec::new());
    loop {
        while let Some(index) = to_process.pop() {
            let node = list[index].node;
            node.n_children(&tree.nodes, 4, &mut children);
            list[index].num_children = children.len();
            if node.has_children() {
                list[index].node_start = buf.len();
                allocate_node(&mut buf, &children)?;
                for (slot, child) in children.iter().enumerate().rev() {
                    list.push(NodeData {
                        node: child,
                        node_start: usize::MAX,
                        triangle_start: usize::MAX,
                        child_node_start: [usize::MAX; 4],
                        child_triangles_start: [usize::MAX; 4],
                        num_children: 0,
                        parent: Some((index, slot)),
                    });
                    if child.has_children() {
                        to_process.push(list.len() - 1);
                    } else {
                        to_process_triangles.push(list.len() - 1);
                    }
                }
            } else {
                list[index].node_start = buf.len();
                let begin = node.triangles_begin as usize;
                let triangles = &tree.triangles[begin..begin + node.num_triangles as usize];
                list[index].triangle_start = packer.pack(triangles, store_user_data, &mut buf)?;
            }
            if let Some((parent, slot)) = list[index].parent {
                let (node_start, triangle_start) =
                    (list[index].node_start, list[index].triangle_start);
                list[parent].child_node_start[slot] = node_start;
                list[parent].child_triangles_start[slot] = triangle_start;
            }
        }
        if to_process_triangles.is_empty() {
            break;
        }
        std::mem::swap(&mut to_process, &mut to_process_triangles);
    }

    // Patch the child offsets now that everything has a place.
    let mut highest_triangle_block = 0;
    for n in list.iter().filter(|n| n.node.has_children()) {
        for i in 0..n.num_children {
            let at = n.node_start + 48 + 4 * i;
            let properties = read_u32(&buf, at);
            let offset = if properties != 0 {
                highest_triangle_block = highest_triangle_block.max(n.child_triangles_start[i]);
                n.child_triangles_start[i]
            } else {
                n.child_node_start[i]
            };
            write_u32(&mut buf, at, properties | encode_offset(offset)?);
        }
    }

    packer.finalize(vertices, &mut buf);

    let root_data = &list[0];
    let root_offset = if root.has_children() {
        root_data.node_start
    } else {
        root_data.triangle_start
    };
    if !root.has_children() {
        highest_triangle_block = root_data.triangle_start;
    }
    if buf.len() != packer.vertices_start + packer.out_vertices.len() * VERTEX_SIZE {
        return Err("Internal Error: Tree memory estimate was incorrect, memory corruption!");
    }
    let mut header = Vec::with_capacity(NODE_HEADER_SIZE);
    push_f32x3(&mut header, root.bounds.min);
    push_f32x3(&mut header, root.bounds.max);
    let root_properties =
        encode_offset(root_offset)? | (root.num_triangles << TRIANGLE_COUNT_SHIFT);
    header.extend_from_slice(&root_properties.to_le_bytes());
    let highest = (highest_triangle_block >> OFFSET_NON_SIGNIFICANT_BITS) as u32;
    header.push((32 - highest.leading_zeros()) as u8);
    buf[..header.len()].copy_from_slice(&header);
    Ok(buf)
}

fn encode_offset(offset: usize) -> Result<u32, &'static str> {
    let shifted = offset >> OFFSET_NON_SIGNIFICANT_BITS;
    if shifted > OFFSET_MASK as usize {
        return Err("NodeCodecQuadTreeHalfFloat: Offset too large. Too much data.");
    }
    Ok(shifted as u32)
}

/// Writes a node with the (outward rounded) bounds and triangle counts of its children; unused
/// slots get an inside out box and the unused triangle count.
fn allocate_node(buf: &mut Vec<u8>, children: &[&Node]) -> Result<(), &'static str> {
    let mut halves = [HALF_FLT_MAX; 24];
    let mut properties = [TRIANGLE_COUNT_MASK << TRIANGLE_COUNT_SHIFT; 4];
    for (i, child) in children.iter().enumerate() {
        let (min, max) = (child.bounds.min, child.bounds.max);
        for axis in 0..3 {
            halves[4 * axis + i] = from_f32(min[axis], Rounding::ToNegInf);
            halves[4 * (axis + 3) + i] = from_f32(max[axis], Rounding::ToPosInf);
        }
        if child.num_triangles >= TRIANGLE_COUNT_MASK {
            return Err("NodeCodecQuadTreeHalfFloat: Too many triangles");
        }
        properties[i] = child.num_triangles << TRIANGLE_COUNT_SHIFT;
    }
    for h in halves {
        buf.extend_from_slice(&h.to_le_bytes());
    }
    for p in properties {
        buf.extend_from_slice(&p.to_le_bytes());
    }
    Ok(())
}

struct TrianglePacker {
    /// Source vertex index to output vertex index (`u32::MAX` while unused).
    vertex_map: Vec<u32>,
    /// Output vertices as source vertex indices, in order of first use.
    out_vertices: Vec<u32>,
    vertices_start: usize,
}

impl TrianglePacker {
    /// Writes a triangle block and returns its offset. Indices are 8 bit relative to a start
    /// vertex, so a vertex used more than 256 vertices ago is stored again.
    fn pack(
        &mut self,
        triangles: &[IndexedTriangle],
        store_user_data: bool,
        buf: &mut Vec<u8>,
    ) -> Result<usize, &'static str> {
        let n = triangles.len();
        let block_start = buf.len();
        let num_out = self.out_vertices.len() as i64;
        let start_vertex = (num_out - 256 + 3 * n as i64).clamp(0, num_out) as usize;
        let offset_to_vertices = self.vertices_start - block_start + start_vertex * VERTEX_SIZE;
        let mut header = (offset_to_vertices >> OFFSET_NON_SIGNIFICANT_BITS) as u32;
        if header > OFFSET_TO_VERTICES_MASK {
            return Err(
                "TriangleCodecIndexed8BitPackSOA4Flags: Offset to vertices doesn't fit. Too much data.",
            );
        }
        let padded = padded_count(n as u32);
        if store_user_data {
            header |= ((padded >> 2) as u32) << OFFSET_TO_VERTICES_BITS;
        }
        buf.extend_from_slice(&header.to_le_bytes());

        for t in (0..padded).step_by(4) {
            let mut block = [0u8; TRIANGLE_BLOCK_SIZE];
            for vertex_nr in 0..3 {
                for i in 0..4 {
                    // Padding triangles are degenerate: all vertices the same.
                    let available = t + i < n;
                    let src = if available {
                        triangles[t + i].idx[vertex_nr]
                    } else {
                        triangles[n - 1].idx[0]
                    };
                    let mapped = &mut self.vertex_map[src as usize];
                    if *mapped == u32::MAX || (*mapped as usize) < start_vertex {
                        *mapped = self.out_vertices.len() as u32;
                        self.out_vertices.push(src);
                    }
                    let relative = *mapped as usize - start_vertex;
                    if relative > 0xff {
                        return Err(
                            "TriangleCodecIndexed8BitPackSOA4Flags: Offset doesn't fit in 8 bit",
                        );
                    }
                    block[4 * vertex_nr + i] = relative as u8;
                    let flags = if available {
                        triangles[t + i].material_index
                    } else {
                        0
                    };
                    if flags > 0xff {
                        return Err(
                            "TriangleCodecIndexed8BitPackSOA4Flags: Material index doesn't fit in 8 bit",
                        );
                    }
                    block[12 + i] = flags as u8;
                }
            }
            buf.extend_from_slice(&block);
        }
        if store_user_data {
            for t in triangles {
                buf.extend_from_slice(&t.user_data.to_le_bytes());
            }
        }
        Ok(block_start)
    }

    /// Appends the quantized vertices and fills in the triangle header.
    fn finalize(&self, vertices: &[Vec3], buf: &mut Vec<u8>) {
        if self.out_vertices.is_empty() {
            return;
        }
        let mut bounds = AABox::EMPTY;
        for &v in &self.out_vertices {
            bounds.encapsulate(vertices[v as usize].into());
        }
        let quantizer = Quantizer::from_bounds(&bounds);
        for &v in &self.out_vertices {
            let [x, y, z] = quantizer.quantize(vertices[v as usize]);
            debug_assert!(x <= COMPONENT_MASK && y <= COMPONENT_MASK && z <= COMPONENT_MASK);
            let xy = x | (y << COMPONENT_BITS);
            let zy = z | ((y >> (32 - COMPONENT_BITS)) << COMPONENT_BITS);
            buf.extend_from_slice(&xy.to_le_bytes());
            buf.extend_from_slice(&zy.to_le_bytes());
        }
        let mut header = Vec::with_capacity(TRIANGLE_HEADER_SIZE);
        push_f32x3(&mut header, bounds.min);
        push_f32x3(&mut header, bounds.size() / COMPONENT_MASK as f32);
        buf[NODE_HEADER_SIZE..NODE_HEADER_SIZE + TRIANGLE_HEADER_SIZE].copy_from_slice(&header);
    }
}
