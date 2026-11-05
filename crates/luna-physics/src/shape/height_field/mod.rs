//! A static terrain: a square grid of height samples, compressed per block, with holes.

#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::collision::active_edges::is_edge_active;
use crate::collision::{
    CastRayCollector, CollidePointCollector, DispatchTable, RayCast, RayCastResult,
    RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::geometry::aabox4::{Bounds4, sort_reverse};
use crate::material::{MaterialRef, default_material};
use crate::math::{Affine3A, LARGE_FLOAT, Quat, Vec3A, Vec4};
use crate::shape::triangle_queries::{self, TriangleVisitor, WalkTriangles};
use crate::shape::{
    DEFAULT_ACTIVE_EDGE_COS_THRESHOLD_ANGLE, MassProperties, Shape, ShapeError, ShapeResult,
    ShapeSettings, ShapeStats, ShapeSubType, ShapeType, SubShapeId, SubShapeIdCreator,
    SupportingFace, TriangleSink, scale_helpers,
};
use crate::soft_body::SoftBodyVertex;

/// A height sample with this value is a hole.
pub const NO_COLLISION_VALUE: f32 = f32::MAX;
/// Most bits a compressed height sample can use.
pub const MAX_BITS_PER_SAMPLE: u32 = 16;
/// Most materials a height field can reference.
pub const MAX_HEIGHT_FIELD_MATERIALS: usize = 256;

/// A grid position is packed as `level << 28 | y << 14 | x`.
const NUM_BITS_XY: u32 = 14;
const MASK_BITS_XY: u32 = (1 << NUM_BITS_XY) - 1;
const LEVEL_SHIFT: u32 = 2 * NUM_BITS_XY;
/// Heights are first quantized to 16 bits; this value marks a hole.
const NO_COLLISION_VALUE_16: u16 = 0xffff;
const MAX_HEIGHT_VALUE_16: u16 = 0xfffe;
const STACK_SIZE: usize = 128;
/// Index of the first range block of each grid level (level n has 4^n blocks).
const GRID_OFFSETS: [u32; 15] = [
    0, 1, 5, 21, 85, 341, 1365, 5461, 21845, 87381, 349525, 1398101, 5592405, 22369621, 89478485,
];

/// Settings for a [`HeightFieldShape`]. Sample `(x, y)` is at
/// `offset + scale * (x, height_samples[y * sample_count + x], y)`.
#[derive(Clone, Debug)]
pub struct HeightFieldShapeSettings {
    pub offset: Vec3A,
    pub scale: Vec3A,
    /// Samples per side; rounded up to a multiple of `block_size` (the padding are holes).
    pub sample_count: u32,
    /// Lowest height to leave room for when compressing (lower samples override it), so
    /// `set_heights` can lower the terrain later.
    pub min_height_value: f32,
    /// Highest height to leave room for when compressing (higher samples override it).
    pub max_height_value: f32,
    /// Reserves room for this many materials so `set_materials` does not have to grow the
    /// material indices.
    pub materials_capacity: u32,
    /// Samples per side of a compressed block, 2 to 8; bigger blocks use less memory but cull
    /// less precisely.
    pub block_size: u32,
    /// Bits per sample, relative to the range of its block, 1 to 16.
    pub bits_per_sample: u32,
    /// `sample_count^2` heights, row major; [`NO_COLLISION_VALUE`] makes a hole.
    pub height_samples: Vec<f32>,
    /// `(sample_count - 1)^2` indices into `materials`, one per cell, or empty.
    pub material_indices: Vec<u8>,
    pub materials: Vec<MaterialRef>,
    /// See [`MeshShapeSettings::active_edge_cos_threshold_angle`](crate::shape::MeshShapeSettings).
    pub active_edge_cos_threshold_angle: f32,
    pub user_data: u64,
}

impl Default for HeightFieldShapeSettings {
    fn default() -> Self {
        Self {
            offset: Vec3A::ZERO,
            scale: Vec3A::ONE,
            sample_count: 0,
            min_height_value: LARGE_FLOAT,
            max_height_value: -LARGE_FLOAT,
            materials_capacity: 0,
            block_size: 2,
            bits_per_sample: 8,
            height_samples: Vec::new(),
            material_indices: Vec::new(),
            materials: Vec::new(),
            active_edge_cos_threshold_angle: DEFAULT_ACTIVE_EDGE_COS_THRESHOLD_ANGLE,
            user_data: 0,
        }
    }
}

impl HeightFieldShapeSettings {
    pub fn new(samples: &[f32], offset: Vec3A, scale: Vec3A, sample_count: u32) -> Self {
        Self {
            offset,
            scale,
            sample_count,
            height_samples: samples.to_vec(),
            ..Default::default()
        }
    }

    /// Lowest and highest sample (ignoring holes, including the min/max height values) and the
    /// scale that quantizes `height - min` to 16 bits.
    pub fn determine_min_and_max_sample(&self) -> (f32, f32, f32) {
        let (mut min, mut max) = (self.min_height_value, self.max_height_value);
        for &h in self
            .height_samples
            .iter()
            .filter(|&&h| h != NO_COLLISION_VALUE)
        {
            min = min.min(h);
            max = max.max(h);
        }
        let height_diff = (max - min).max(1.0e-6);
        (min, max, f32::from(MAX_HEIGHT_VALUE_16) / height_diff)
    }

    /// The fewest bits per sample (1 to 16) that keep every sample within `max_error` of its
    /// value, given the block size (`scale.y` not included).
    pub fn calculate_bits_per_sample_for_error(&self, max_error: f32) -> u32 {
        let mut bits_per_sample = 1;
        let (min_value, max_value, scale) = self.determine_min_and_max_sample();
        if min_value >= max_value {
            return bits_per_sample;
        }
        let (n, bs) = (self.sample_count, self.block_size);
        let h = |x: u32, y: u32| self.height_samples[(y * n + x) as usize];
        for y in (0..n).step_by(bs as usize) {
            for x in (0..n).step_by(bs as usize) {
                // Block range including the next row and column, as the triangles reach them.
                let (mut block_min, mut block_max) = (f32::MAX, -f32::MAX);
                for bx in x..(x + bs + 1).min(n) {
                    for by in y..(y + bs + 1).min(n) {
                        let v = h(bx, by);
                        if v != NO_COLLISION_VALUE {
                            block_min = block_min.min(v);
                            block_max = block_max.max(v);
                        }
                    }
                }
                if block_min >= block_max {
                    continue;
                }
                block_min = min_value + ((block_min - min_value) * scale).floor() / scale;
                block_max = min_value + ((block_max - min_value) * scale).ceil() / scale;
                let block_height = block_max - block_min;
                for bx in x..x + bs {
                    for by in y..y + bs {
                        let height = h(bx, by);
                        if height == NO_COLLISION_VALUE {
                            continue;
                        }
                        loop {
                            let sample_mask = ((1u32 << bits_per_sample) - 1) as f32;
                            let quantized = ((height - block_min) * sample_mask / block_height)
                                .floor()
                                .clamp(0.0, sample_mask - 1.0);
                            let dequantized =
                                block_min + (quantized + 0.5) * block_height / sample_mask;
                            if (dequantized - height).abs() <= max_error {
                                break;
                            }
                            bits_per_sample += 1;
                            if bits_per_sample == MAX_BITS_PER_SAMPLE {
                                return MAX_BITS_PER_SAMPLE;
                            }
                        }
                    }
                }
            }
        }
        bits_per_sample
    }
}

impl ShapeSettings for HeightFieldShapeSettings {
    fn create(&self) -> ShapeResult {
        Ok(Arc::new(HeightFieldShape::new(self)?))
    }
}

/// Height range of a 2 x 2 group of blocks (left top, right top, left bottom, right bottom).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RangeBlock {
    pub(super) min: [u16; 4],
    pub(super) max: [u16; 4],
}

/// A static height field. Samples are stored per `block_size^2` block with `bits_per_sample`
/// bits relative to the block's height range, under a hierarchy of 2 x 2 range blocks that
/// queries walk to cull. Each cell holds two triangles; a sub shape id is
/// `(x + y * sample_count) * 2 + triangle`.
///
/// Edits (`set_heights`, `set_materials`) take `&mut self`: clone the shape to edit one that is
/// shared, then hand the clone to the bodies using it.
#[derive(Clone, Debug)]
pub struct HeightFieldShape {
    pub(super) offset: Vec3A,
    pub(super) scale: Vec3A,
    pub(super) sample_count: u32,
    pub(super) block_size: u32,
    pub(super) bits_per_sample: u32,
    /// All bits of a sample set; the value of a hole.
    pub(super) sample_mask: u16,
    /// Quantized height range of the whole field, for the bounds.
    pub(super) min_sample: u16,
    pub(super) max_sample: u16,
    /// Grid levels of range blocks, level n at `GRID_OFFSETS[n]` (the finest level has a stride
    /// of `(num_blocks + 1) / 2`, the others `2^n`).
    pub(super) range_blocks: Vec<RangeBlock>,
    /// `bits_per_sample` per sample (+2 bytes so 3 bytes can always be read). Empty when the
    /// field has no collision at all.
    pub(super) height_samples: Vec<u8>,
    /// 3 bits per cell for its lower left triangle (+1 byte so 2 bytes can always be read).
    pub(super) active_edges: Vec<u8>,
    pub(super) materials: Vec<MaterialRef>,
    /// `num_bits_per_material_index` bits per cell (+1 byte).
    pub(super) material_indices: Vec<u8>,
    pub(super) num_bits_per_material_index: u32,
    pub(super) user_data: u64,
}

fn read_bits16(data: &[u8], bit: usize) -> u16 {
    let b = bit >> 3;
    (u16::from(data[b]) | (u16::from(data[b + 1]) << 8)) >> (bit & 7)
}

fn write_bits16(data: &mut [u8], bit: usize, mask: u16, value: u16) {
    let b = bit >> 3;
    let shift = bit & 7;
    let mut v = u16::from(data[b]) | (u16::from(data[b + 1]) << 8);
    v &= !(mask << shift);
    v |= value << shift;
    data[b] = v as u8;
    data[b + 1] = (v >> 8) as u8;
}

fn max_level(num_blocks: u32) -> u32 {
    32 - (num_blocks - 1).leading_zeros()
}

impl HeightFieldShape {
    pub fn new(settings: &HeightFieldShapeSettings) -> Result<Self, ShapeError> {
        if !(2..=8).contains(&settings.block_size) {
            return Err(ShapeError::new(
                "HeightFieldShape: Block size must be in the range [2, 8]!",
            ));
        }
        if !(1..=MAX_BITS_PER_SAMPLE).contains(&settings.bits_per_sample) {
            return Err(ShapeError::new(
                "HeightFieldShape: Bits per sample must be in the range [1, 16]!",
            ));
        }
        let block_size = settings.block_size;
        let sample_count = settings.sample_count.div_ceil(block_size) * block_size;
        let mut shape = Self {
            offset: settings.offset,
            scale: settings.scale,
            sample_count,
            block_size,
            bits_per_sample: settings.bits_per_sample,
            sample_mask: ((1u32 << settings.bits_per_sample) - 1) as u16,
            min_sample: NO_COLLISION_VALUE_16,
            max_sample: NO_COLLISION_VALUE_16,
            range_blocks: Vec::new(),
            height_samples: Vec::new(),
            active_edges: Vec::new(),
            materials: settings.materials.clone(),
            material_indices: Vec::new(),
            num_bits_per_material_index: 0,
            user_data: settings.user_data,
        };
        let num_blocks = shape.num_blocks();
        if num_blocks < 2 {
            return Err(ShapeError::new("HeightFieldShape: Sample count too low!"));
        }
        if num_blocks > 1 << NUM_BITS_XY {
            return Err(ShapeError::new("HeightFieldShape: Sample count too high!"));
        }
        if shape.sub_shape_id_bits() > SubShapeId::MAX_BITS {
            return Err(ShapeError::new(
                "HeightFieldShape: Size exceeds the amount of available sub shape ID bits!",
            ));
        }
        if !shape.materials.is_empty() {
            if shape.materials.len() > MAX_HEIGHT_FIELD_MATERIALS {
                return Err(ShapeError::new(
                    "Supporting max 256 materials per height field",
                ));
            }
            if let Some(&m) = settings
                .material_indices
                .iter()
                .find(|&&m| m as usize >= shape.materials.len())
            {
                return Err(ShapeError::new(format!(
                    "Material {m} is beyond material list (size: {})",
                    shape.materials.len()
                )));
            }
        } else if !settings.material_indices.is_empty() {
            return Err(ShapeError::new(
                "No materials present, mMaterialIndices should be empty",
            ));
        }
        let in_count = settings.sample_count as usize;
        if settings.height_samples.len() != in_count * in_count {
            return Err(ShapeError::new(
                "HeightFieldShape: Need sample count squared height samples!",
            ));
        }
        if !settings.material_indices.is_empty()
            && settings.material_indices.len() != (in_count - 1) * (in_count - 1)
        {
            return Err(ShapeError::new(
                "HeightFieldShape: Need (sample count - 1) squared material indices!",
            ));
        }

        let (mut min_value, max_value, scale) = settings.determine_min_and_max_sample();
        if min_value > max_value {
            // No collision anywhere: keep no data at all.
            shape.materials.clear();
            return Ok(shape);
        }
        shape.allocate_buffers();

        // Quantize to 16 bits (floor, so +1 is an upper bound), padding with holes.
        let n = sample_count as usize;
        let sample = |x: usize, y: usize| {
            if x < in_count && y < in_count {
                settings.height_samples[y * in_count + x]
            } else {
                NO_COLLISION_VALUE
            }
        };
        let mut quantized = Vec::with_capacity(n * n);
        for y in 0..n {
            for x in 0..n {
                let h = sample(x, y);
                quantized.push(if h == NO_COLLISION_VALUE {
                    NO_COLLISION_VALUE_16
                } else {
                    ((scale * (h - min_value)).floor() as i32)
                        .clamp(0, i32::from(MAX_HEIGHT_VALUE_16) - 1) as u16
                });
            }
        }

        // Positions add 0.5 to every quantized sample to halve the average error; shift the
        // offset so the lowest value is still exact (a flat field stays flat).
        min_value -= 0.5 / (scale * f32::from(shape.sample_mask));
        shape.offset.y += shape.scale.y * min_value;
        shape.scale.y /= scale;

        // Height ranges per block as if the block count were a power of 2 (simpler to halve),
        // each including the next row and column the triangles reach.
        let max_level = max_level(num_blocks);
        let num_blocks_pow2 = num_blocks.next_power_of_two() as usize;
        let bs = block_size as usize;
        let mut ranges: Vec<Vec<(u16, u16)>> = vec![Vec::new(); max_level as usize + 1];
        let finest = ranges.last_mut().unwrap();
        for y in 0..num_blocks_pow2 {
            for x in 0..num_blocks_pow2 {
                let (mut lo, mut hi) = (0xffffu16, 0u16);
                let max_bx = if x == num_blocks_pow2 - 1 { bs } else { bs + 1 };
                let max_by = if y == num_blocks_pow2 - 1 { bs } else { bs + 1 };
                for by in 0..max_by {
                    for bx in 0..max_bx {
                        let (sx, sy) = (x * bs + bx, y * bs + by);
                        if sx < n && sy < n {
                            let h = quantized[sy * n + sx];
                            if h != NO_COLLISION_VALUE_16 {
                                lo = lo.min(h);
                                hi = hi.max(h + 1);
                            }
                        }
                    }
                }
                finest.push((lo, hi));
            }
        }
        for level in (0..max_level as usize).rev() {
            let src = &ranges[level + 1];
            let n_dst = 1 << level;
            let mut dst = Vec::with_capacity(n_dst * n_dst);
            for y in 0..n_dst {
                for x in 0..n_dst {
                    let (mut lo, mut hi) = (0xffffu16, 0u16);
                    for by in 0..2 {
                        for bx in 0..2 {
                            let r = src[(y * 2 + by) * n_dst * 2 + x * 2 + bx];
                            lo = lo.min(r.0);
                            hi = hi.max(r.1);
                        }
                    }
                    dst.push((lo, hi));
                }
            }
            ranges[level] = dst;
        }
        (shape.min_sample, shape.max_sample) = ranges[0][0];

        // Store levels 1.. as 2 x 2 range blocks; the finest level only up to the real blocks.
        let max_stride = ((num_blocks + 1) >> 1) as usize;
        shape.range_blocks.clear();
        for (level, grid) in ranges.iter().enumerate().skip(1) {
            let in_n = 1 << (level - 1);
            let out_n = in_n.min(max_stride);
            for y in 0..out_n {
                for x in 0..out_n {
                    let mut rb = RangeBlock::default();
                    for by in 0..2 {
                        for bx in 0..2 {
                            let r = grid[(y * 2 + by) * 2 * in_n + x * 2 + bx];
                            rb.min[by * 2 + bx] = r.0;
                            rb.max[by * 2 + bx] = r.1;
                        }
                    }
                    shape.range_blocks.push(rb);
                }
            }
        }

        // Quantize the samples relative to their block's range, using the middles of
        // `sample_mask` segments (the mask itself means a hole).
        let finest = &ranges[max_level as usize];
        let mask = shape.sample_mask;
        for y in 0..n {
            for x in 0..n {
                let h = sample(x, y);
                let value = if h == NO_COLLISION_VALUE {
                    mask
                } else {
                    let (lo, hi) = finest[(y / bs) * num_blocks_pow2 + x / bs];
                    let h_min = min_value + 0.5 / (scale * f32::from(mask)) + f32::from(lo) / scale;
                    let h_delta = f32::from(hi - lo) / scale;
                    (((h - h_min) * f32::from(mask) / h_delta).floor() as i32)
                        .clamp(0, i32::from(mask) - 1) as u16
                };
                shape.write_sample(x as u32, y as u32, value);
            }
        }

        // Everything is active until computed (the field's border and the padding stay so).
        shape.active_edges.fill(0xff);
        shape.calculate_active_edges(
            0,
            0,
            settings.sample_count - 1,
            settings.sample_count - 1,
            &settings.height_samples,
            0,
            0,
            in_count,
            settings.scale.y,
            settings.active_edge_cos_threshold_angle,
        );

        if shape.materials.len() > 1 || settings.materials_capacity > 1 {
            shape.num_bits_per_material_index = 32
                - ((shape.materials.len() as u32).max(settings.materials_capacity) - 1)
                    .leading_zeros();
            let out_count = n - 1;
            let mut indices = vec![0u8; out_count * out_count];
            // Without indices every cell uses the first material.
            if shape.materials.len() > 1 && !settings.material_indices.is_empty() {
                let in_count_min_1 = in_count - 1;
                for y in 0..in_count_min_1.min(out_count) {
                    for x in 0..in_count_min_1.min(out_count) {
                        indices[y * out_count + x] =
                            settings.material_indices[x + y * in_count_min_1];
                    }
                }
            }
            shape.store_material_indices(&indices);
        }
        Ok(shape)
    }

    fn num_blocks(&self) -> u32 {
        self.sample_count / self.block_size
    }

    /// Lengths of the range blocks, height samples, active edges and material indices of a
    /// field with collision.
    fn buffer_sizes(&self) -> [u64; 4] {
        let num_blocks = self.num_blocks();
        let max_stride = u64::from((num_blocks + 1) >> 1);
        let (n, cells) = (
            u64::from(self.sample_count),
            u64::from(self.sample_count - 1).pow(2),
        );
        let bits = u64::from(self.num_bits_per_material_index);
        [
            u64::from(GRID_OFFSETS[max_level(num_blocks) as usize - 1]) + max_stride * max_stride,
            (n * n * u64::from(self.bits_per_sample)).div_ceil(8) + 2,
            (cells * 3).div_ceil(8) + 1,
            if bits == 0 {
                0
            } else {
                (cells * bits).div_ceil(8) + 1
            },
        ]
    }

    fn allocate_buffers(&mut self) {
        let [range_blocks, height_samples, active_edges, _] =
            self.buffer_sizes().map(|n| n as usize);
        self.range_blocks = vec![RangeBlock::default(); range_blocks];
        self.height_samples = vec![0; height_samples];
        self.active_edges = vec![0; active_edges];
    }

    /// True when a restored field's sizes, bit counts and buffers agree, so reading it stays
    /// inside its buffers.
    pub(in crate::shape) fn is_valid_layout(&self) -> bool {
        let valid = (2..=8).contains(&self.block_size)
            && self.sample_count.is_multiple_of(self.block_size)
            && (2..=1 << NUM_BITS_XY).contains(&self.num_blocks())
            && self.sub_shape_id_bits() <= SubShapeId::MAX_BITS
            && (1..=MAX_BITS_PER_SAMPLE).contains(&self.bits_per_sample)
            && self.num_bits_per_material_index <= 8
            && self.offset.is_finite()
            && self.scale.is_finite();
        if !valid {
            return false;
        }
        let lengths = [
            self.range_blocks.len(),
            self.height_samples.len(),
            self.active_edges.len(),
            self.material_indices.len(),
        ]
        .map(|n| n as u64);
        if self.height_samples.is_empty() {
            // A field without collision keeps no data at all.
            lengths == [0; 4]
        } else {
            lengths == self.buffer_sizes()
        }
    }

    /// The highest material index any cell uses.
    pub(in crate::shape) fn max_material_index(&self) -> usize {
        let n = self.sample_count - 1;
        if self.material_indices.is_empty() {
            return 0;
        }
        (0..n)
            .flat_map(|y| (0..n).map(move |x| (x, y)))
            .map(|(x, y)| self.material_index_at(x, y) as usize)
            .max()
            .unwrap_or(0)
    }

    fn sub_shape_id_bits(&self) -> u32 {
        // X, Y and 1 bit for the triangle in the cell.
        2 * (32 - (self.sample_count - 1).leading_zeros()) + 1
    }

    fn encode_sub_shape_id(
        &self,
        creator: SubShapeIdCreator,
        x: u32,
        y: u32,
        t: u32,
    ) -> SubShapeId {
        creator
            .push_id(
                (x + y * self.sample_count) * 2 + t,
                self.sub_shape_id_bits(),
            )
            .id()
    }

    /// The cell `(x, y)` and triangle (0: lower left, 1: upper right) of a sub shape id.
    pub fn sub_shape_coordinates(&self, id: SubShapeId) -> (u32, u32, u32) {
        let (value, rest) = id.pop_id(self.sub_shape_id_bits());
        debug_assert!(rest.is_empty(), "Invalid sub shape id");
        let cell = value >> 1;
        (
            cell % self.sample_count,
            cell / self.sample_count,
            value & 1,
        )
    }

    /// Samples per side (a multiple of the block size).
    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    pub fn block_size(&self) -> u32 {
        self.block_size
    }

    /// The lowest height `set_heights` can store.
    pub fn min_height_value(&self) -> f32 {
        self.offset.y
    }

    /// The highest height `set_heights` can store.
    pub fn max_height_value(&self) -> f32 {
        self.offset.y + self.scale.y * f32::from(MAX_HEIGHT_VALUE_16)
    }

    pub fn material_list(&self) -> &[MaterialRef] {
        &self.materials
    }

    fn read_sample(&self, x: u32, y: u32) -> u16 {
        let bit = (y * self.sample_count + x) as usize * self.bits_per_sample as usize;
        let b = bit >> 3;
        let d = &self.height_samples;
        let v = u32::from(d[b]) | (u32::from(d[b + 1]) << 8) | (u32::from(d[b + 2]) << 16);
        (v >> (bit & 7)) as u16 & self.sample_mask
    }

    fn write_sample(&mut self, x: u32, y: u32, value: u16) {
        let bit = (y * self.sample_count + x) as usize * self.bits_per_sample as usize;
        let (b, shift) = (bit >> 3, bit & 7);
        let d = &mut self.height_samples;
        let mut v = u32::from(d[b]) | (u32::from(d[b + 1]) << 8) | (u32::from(d[b + 2]) << 16);
        v &= !(u32::from(self.sample_mask) << shift);
        v |= u32::from(value) << shift;
        d[b..b + 3].copy_from_slice(&v.to_le_bytes()[..3]);
    }

    /// Index of the finest range block holding block `(bx, by)` and the slot in it.
    fn range_block_index(&self, bx: u32, by: u32, offset: u32, stride: u32) -> (usize, usize) {
        debug_assert!(bx < self.num_blocks() && by < self.num_blocks());
        let index = offset + (by >> 1) * stride + (bx >> 1);
        (index as usize, (((by & 1) << 1) + (bx & 1)) as usize)
    }

    fn finest_range_blocks(&self) -> (u32, u32) {
        let num_blocks = self.num_blocks();
        (
            GRID_OFFSETS[max_level(num_blocks) as usize - 1],
            (num_blocks + 1) >> 1,
        )
    }

    /// Offset and scale that turn a sample of block `(bx, by)` into a 16 bit height.
    fn block_offset_and_scale(&self, bx: u32, by: u32, offset: u32, stride: u32) -> (f32, f32) {
        let (index, slot) = self.range_block_index(bx, by, offset, stride);
        let block = &self.range_blocks[index];
        (
            f32::from(block.min[slot]),
            f32::from(block.max[slot].wrapping_sub(block.min[slot])) / f32::from(self.sample_mask),
        )
    }

    /// Position of sample `(x, y)` and whether it is a hole, given its block's offset and scale.
    fn position_in_block(
        &self,
        x: u32,
        y: u32,
        block_offset: f32,
        block_scale: f32,
    ) -> (Vec3A, bool) {
        let sample = self.read_sample(x, y);
        let h = block_offset + (0.5 + f32::from(sample)) * block_scale;
        (
            self.offset + self.scale * Vec3A::new(x as f32, h, y as f32),
            sample == self.sample_mask,
        )
    }

    /// Position of sample `(x, y)` (in shape space).
    pub fn position(&self, x: u32, y: u32) -> Vec3A {
        if self.height_samples.is_empty() {
            return self.offset + self.scale * Vec3A::new(x as f32, 0.0, y as f32);
        }
        let (offset, stride) = self.finest_range_blocks();
        let (o, s) =
            self.block_offset_and_scale(x / self.block_size, y / self.block_size, offset, stride);
        self.position_in_block(x, y, o, s).0
    }

    /// True when sample `(x, y)` is a hole.
    pub fn is_no_collision(&self, x: u32, y: u32) -> bool {
        self.height_samples.is_empty() || self.read_sample(x, y) == self.sample_mask
    }

    /// Drops `local_position` along Y onto the surface; `None` over a hole or outside the field.
    pub fn project_onto_surface(&self, local_position: Vec3A) -> Option<(Vec3A, SubShapeId)> {
        if self.height_samples.is_empty() {
            return None;
        }
        let p = (local_position - self.offset) / self.scale;
        let last = (self.sample_count - 1) as f32;
        if !(0.0..last).contains(&p.x) || !(0.0..last).contains(&p.z) {
            return None;
        }
        let (x, y) = (p.x.floor() as u32, p.z.floor() as u32);
        let (x_frac, y_frac) = (p.x - x as f32, p.z - y as f32);
        if self.is_no_collision(x, y) || self.is_no_collision(x + 1, y + 1) {
            return None;
        }
        let v1 = self.position(x, y);
        let v2 = self.position(x + 1, y + 1);
        if y_frac >= x_frac {
            if self.is_no_collision(x, y + 1) {
                return None;
            }
            let v3 = self.position(x, y + 1);
            let surface = v1 + y_frac * (v3 - v1) + x_frac * (v2 - v3);
            Some((
                surface,
                self.encode_sub_shape_id(SubShapeIdCreator::new(), x, y, 0),
            ))
        } else {
            if self.is_no_collision(x + 1, y) {
                return None;
            }
            let v3 = self.position(x + 1, y);
            let surface = v1 + y_frac * (v2 - v3) + x_frac * (v3 - v1);
            Some((
                surface,
                self.encode_sub_shape_id(SubShapeIdCreator::new(), x, y, 1),
            ))
        }
    }

    /// Writes the (decompressed) heights of `size_x * size_y` samples starting at `(x, y)` into
    /// `out` with rows `stride` apart; holes are [`NO_COLLISION_VALUE`]. Start and size must be
    /// multiples of the block size.
    pub fn get_heights(
        &self,
        x: u32,
        y: u32,
        size_x: u32,
        size_y: u32,
        out: &mut [f32],
        stride: usize,
    ) {
        if size_x == 0 || size_y == 0 {
            return;
        }
        let bs = self.block_size;
        assert!([x, y, size_x, size_y].iter().all(|v| v.is_multiple_of(bs)));
        assert!(x + size_x <= self.sample_count && y + size_y <= self.sample_count);
        if self.height_samples.is_empty() {
            for row in 0..size_y as usize {
                out[row * stride..row * stride + size_x as usize].fill(self.offset.y);
            }
            return;
        }
        let (offset, rb_stride) = self.finest_range_blocks();
        for block_y in 0..size_y / bs {
            for block_x in 0..size_x / bs {
                let (o, s) = self.block_offset_and_scale(
                    x / bs + block_x,
                    y / bs + block_y,
                    offset,
                    rb_stride,
                );
                // The math of `position_in_block`, folded for the inner loop.
                let s = s * self.scale.y;
                let o = self.offset.y + self.scale.y * o + 0.5 * s;
                for sy in 0..bs {
                    for sx in 0..bs {
                        let (ox, oy) = (block_x * bs + sx, block_y * bs + sy);
                        let sample = self.read_sample(x + ox, y + oy);
                        out[oy as usize * stride + ox as usize] = if sample != self.sample_mask {
                            o + f32::from(sample) * s
                        } else {
                            NO_COLLISION_VALUE
                        };
                    }
                }
            }
        }
    }

    /// Replaces the heights of `size_x * size_y` samples starting at `(x, y)` (multiples of the
    /// block size) from `heights` with rows `stride` apart. Values are clamped to the range the
    /// field was created with; [`NO_COLLISION_VALUE`] makes a hole. The blocks before the
    /// region are recompressed too (some precision loss) and active edges are recomputed.
    #[allow(clippy::too_many_arguments)]
    pub fn set_heights(
        &mut self,
        x: u32,
        y: u32,
        size_x: u32,
        size_y: u32,
        heights: &[f32],
        stride: usize,
        active_edge_cos_threshold_angle: f32,
    ) {
        if size_x == 0 || size_y == 0 {
            return;
        }
        let (n, bs) = (self.sample_count, self.block_size);
        assert!(
            !self.height_samples.is_empty(),
            "height field has no collision"
        );
        assert!([x, y, size_x, size_y].iter().all(|v| v.is_multiple_of(bs)));
        assert!(x + size_x <= n && y + size_y <= n);

        // The blocks before the region change range (they reach into it), the blocks after it
        // are needed for the ranges of the region.
        let (mut affected_x, mut affected_y, mut affected_size_x, mut affected_size_y) =
            (x, y, size_x, size_y);
        if x > 0 {
            affected_x -= bs;
            affected_size_x += bs;
        }
        if y > 0 {
            affected_y -= bs;
            affected_size_y += bs;
        }
        let heights_size_x = affected_size_x + if x + size_x < n { bs } else { 0 };
        let heights_size_y = affected_size_y + if y + size_y < n { bs } else { 0 };
        let w = heights_size_x as usize;
        let mut temp = vec![0.0; w * heights_size_y as usize];
        let (offset_x, offset_y) = ((x - affected_x) as usize, (y - affected_y) as usize);
        // Above, left, the new heights, right, below.
        self.get_heights(
            affected_x,
            affected_y,
            heights_size_x,
            offset_y as u32,
            &mut temp,
            w,
        );
        self.get_heights(
            affected_x,
            y,
            offset_x as u32,
            size_y,
            &mut temp[offset_y * w..],
            w,
        );
        for row in 0..size_y as usize {
            let dst = (offset_y + row) * w + offset_x;
            temp[dst..dst + size_x as usize]
                .copy_from_slice(&heights[row * stride..row * stride + size_x as usize]);
        }
        let right_x = x + size_x;
        self.get_heights(
            right_x,
            y,
            affected_x + heights_size_x - right_x,
            size_y,
            &mut temp[offset_y * w + (right_x - affected_x) as usize..],
            w,
        );
        let below_y = y + size_y;
        self.get_heights(
            affected_x,
            below_y,
            heights_size_x,
            affected_y + heights_size_y - below_y,
            &mut temp[(below_y - affected_y) as usize * w..],
            w,
        );

        let (rb_offset, rb_stride) = self.finest_range_blocks();
        let mut num_blocks_x = affected_size_x / bs;
        let mut num_blocks_y = affected_size_y / bs;
        let mut block_start_x = affected_x / bs;
        let mut block_start_y = affected_y / bs;
        let h = |sx: u32, sy: u32| temp[sy as usize * w + sx as usize];
        for block_y in 0..num_blocks_y {
            for block_x in 0..num_blocks_x {
                let (start_x, start_y) = (block_x * bs, block_y * bs);
                // Quantized range, including the next row and column.
                let (mut lo, mut hi) = (0xffff_i32, 0_i32);
                for sy in start_y..(start_y + bs + 1).min(n - affected_y) {
                    for sx in start_x..(start_x + bs + 1).min(n - affected_x) {
                        let v = h(sx, sy);
                        if v != NO_COLLISION_VALUE {
                            let q = (((v - self.offset.y) / self.scale.y).floor() as i32)
                                .clamp(0, i32::from(MAX_HEIGHT_VALUE_16) - 1);
                            lo = lo.min(q);
                            hi = hi.max(q + 1);
                        }
                    }
                }
                if lo > hi {
                    (lo, hi) = (
                        i32::from(NO_COLLISION_VALUE_16),
                        i32::from(NO_COLLISION_VALUE_16),
                    );
                }
                let (index, slot) = self.range_block_index(
                    block_start_x + block_x,
                    block_start_y + block_y,
                    rb_offset,
                    rb_stride,
                );
                self.range_blocks[index].min[slot] = lo as u16;
                self.range_blocks[index].max[slot] = hi as u16;

                // The inverse of `position_in_block` without the 0.5 (quantizing rounds down).
                let scale = (hi - lo) as f32 / f32::from(self.sample_mask) * self.scale.y;
                let offset = self.offset.y + lo as f32 * self.scale.y;
                for sy in start_y..start_y + bs {
                    for sx in start_x..start_x + bs {
                        let v = h(sx, sy);
                        let q = if v != NO_COLLISION_VALUE {
                            (((v - offset) / scale).floor() as i32)
                                .clamp(0, i32::from(self.sample_mask) - 1)
                                as u16
                        } else {
                            self.sample_mask
                        };
                        self.write_sample(affected_x + sx, affected_y + sy, q);
                    }
                }
            }
        }

        // Active edges, with a margin for the triangles connecting to the region.
        let ae_x = x.saturating_sub(2);
        let ae_y = y.saturating_sub(2);
        let ae_size_x = (x + size_x + 1).min(n - 1) - ae_x;
        let ae_size_y = (y + size_y + 1).min(n - 1) - ae_y;
        self.calculate_active_edges(
            ae_x,
            ae_y,
            ae_size_x,
            ae_size_y,
            &temp,
            affected_x,
            affected_y,
            w,
            1.0,
            active_edge_cos_threshold_angle,
        );

        // Propagate the ranges up the hierarchy.
        let mut num_blocks = self.num_blocks();
        let mut level = max_level(num_blocks);
        let (mut src_offset, mut src_stride) = (rb_offset, rb_stride);
        while level > 1 {
            // Coarser levels are stored with a stride of 2^level.
            let dst_offset = GRID_OFFSETS[level as usize - 2];
            let dst_stride = 1 << (level - 2);
            if block_start_x & 1 != 0 {
                block_start_x -= 1;
                num_blocks_x += 1;
            }
            if block_start_y & 1 != 0 {
                block_start_y -= 1;
                num_blocks_y += 1;
            }
            for by in (block_start_y..block_start_y + num_blocks_y).step_by(2) {
                for bx in (block_start_x..block_start_x + num_blocks_x).step_by(2) {
                    let src = self.range_blocks
                        [(src_offset + (by >> 1) * src_stride + (bx >> 1)) as usize];
                    let (mut lo, mut hi) = (0xffffu16, 0u16);
                    for i in 0..4 {
                        if src.min[i] != NO_COLLISION_VALUE_16 {
                            lo = lo.min(src.min[i]);
                            hi = hi.max(src.max[i]);
                        }
                    }
                    let (dbx, dby) = (bx >> 1, by >> 1);
                    let index = (dst_offset + (dby >> 1) * dst_stride + (dbx >> 1)) as usize;
                    let slot = (((dby & 1) << 1) + (dbx & 1)) as usize;
                    self.range_blocks[index].min[slot] = lo;
                    self.range_blocks[index].max[slot] = hi;
                }
            }
            level -= 1;
            num_blocks >>= 1;
            block_start_x >>= 1;
            block_start_y >>= 1;
            num_blocks_x = num_blocks_x.div_ceil(2).min(num_blocks);
            num_blocks_y = num_blocks_y.div_ceil(2).min(num_blocks);
            (src_offset, src_stride) = (dst_offset, dst_stride);
        }

        let root = self.range_blocks[0];
        (self.min_sample, self.max_sample) = (0xffff, 0);
        for i in 0..4 {
            if root.min[i] != NO_COLLISION_VALUE_16 {
                self.min_sample = self.min_sample.min(root.min[i]);
                self.max_sample = self.max_sample.max(root.max[i]);
            }
        }
    }

    /// Recomputes the active edge bits of the cells in the region from `heights`, which starts at
    /// sample `(heights_x, heights_y)` with rows `stride` apart and must cover the region plus
    /// one row and column. Heights are multiplied by `heights_scale`. The left column's left edges
    /// and the bottom row's bottom edges are left alone (their neighbours are outside).
    #[allow(clippy::too_many_arguments)]
    fn calculate_active_edges(
        &mut self,
        x: u32,
        y: u32,
        size_x: u32,
        size_y: u32,
        heights: &[f32],
        heights_x: u32,
        heights_y: u32,
        stride: usize,
        heights_scale: f32,
        cos_threshold: f32,
    ) {
        let h = |cx: u32, cy: u32| {
            heights[(y - heights_y + cy) as usize * stride + (x - heights_x + cx) as usize]
        };
        let valid = |v: f32| v != NO_COLLISION_VALUE;
        let (sx, sz, s) = (self.scale.x, self.scale.z, heights_scale);

        // Normals of the lower left and upper right triangle of every cell (zero for holes).
        let w = size_x as usize;
        let mut normals = vec![[Vec3A::ZERO; 2]; w * size_y as usize];
        for cy in 0..size_y {
            for cx in 0..size_x {
                let (x1y1, x2y2) = (h(cx, cy), h(cx + 1, cy + 1));
                if !valid(x1y1) || !valid(x2y2) {
                    continue;
                }
                let n = &mut normals[cy as usize * w + cx as usize];
                let x1y2 = h(cx, cy + 1);
                if valid(x1y2) {
                    let a = Vec3A::new(sx, s * (x2y2 - x1y2), 0.0);
                    let b = Vec3A::new(0.0, s * (x1y1 - x1y2), -sz);
                    n[0] = a.cross(b).normalize();
                }
                let x2y1 = h(cx + 1, cy);
                if valid(x2y1) {
                    let a = Vec3A::new(-sx, s * (x1y1 - x2y1), 0.0);
                    let b = Vec3A::new(0.0, s * (x2y2 - x2y1), sz);
                    n[1] = a.cross(b).normalize();
                }
            }
        }

        let cells = (self.sample_count - 1) as usize;
        for cy in 0..size_y {
            for cx in 0..size_x {
                let (x1y1, x1y2, x2y2) = (h(cx, cy), h(cx, cy + 1), h(cx + 1, cy + 1));
                let normal = |nx: u32, ny: u32, t: usize| normals[ny as usize * w + nx as usize][t];
                let (mut mask, mut flags) = (0b111u16, 0u16);
                if cx == 0 {
                    mask &= 0b110;
                } else if valid(x1y1) && valid(x1y2) {
                    let dir = Vec3A::new(0.0, s * (x1y2 - x1y1), sz);
                    if is_edge_active(normal(cx, cy, 0), normal(cx - 1, cy, 1), dir, cos_threshold)
                    {
                        flags |= 0b001;
                    }
                }
                if cy == size_y - 1 {
                    mask &= 0b101;
                } else if valid(x1y2) && valid(x2y2) {
                    let dir = Vec3A::new(sx, s * (x2y2 - x1y2), 0.0);
                    if is_edge_active(normal(cx, cy, 0), normal(cx, cy + 1, 1), dir, cos_threshold)
                    {
                        flags |= 0b010;
                    }
                }
                if valid(x1y1) && valid(x2y2) {
                    let dir = Vec3A::new(-sx, s * (x1y1 - x2y2), -sz);
                    if is_edge_active(normal(cx, cy, 0), normal(cx, cy, 1), dir, cos_threshold) {
                        flags |= 0b100;
                    }
                }
                let bit = 3 * ((y + cy) as usize * cells + (x + cx) as usize);
                let old = read_bits16(&self.active_edges, bit) & 0b111;
                write_bits16(&mut self.active_edges, bit, 0b111, (old & !mask) | flags);
            }
        }
    }

    /// Active edge bits of a triangle. Only the lower left triangle of a cell is stored; the
    /// upper right one shares its edges with its three neighbours. The border is always active.
    fn edge_flags(&self, x: u32, y: u32, t: u32) -> u8 {
        debug_assert!(x < self.sample_count - 1 && y < self.sample_count - 1);
        if t == 0 {
            let bit = 3 * (x + y * (self.sample_count - 1)) as usize;
            return (read_bits16(&self.active_edges, bit) & 0b111) as u8;
        }
        let diagonal = self.edge_flags(x, y, 0) & 0b100 != 0;
        let vertical = x == self.sample_count - 2 || self.edge_flags(x + 1, y, 0) & 0b001 != 0;
        let horizontal = y == 0 || self.edge_flags(x, y - 1, 0) & 0b010 != 0;
        u8::from(diagonal) | (u8::from(vertical) << 1) | (u8::from(horizontal) << 2)
    }

    fn material_bits_mask(&self) -> u16 {
        ((1u32 << self.num_bits_per_material_index) - 1) as u16
    }

    fn store_material_indices(&mut self, indices: &[u8]) {
        let bits = self.num_bits_per_material_index as usize;
        self.material_indices = vec![0; (indices.len() * bits).div_ceil(8) + 1];
        let mask = self.material_bits_mask();
        for (i, &m) in indices.iter().enumerate() {
            write_bits16(&mut self.material_indices, i * bits, mask, u16::from(m));
        }
    }

    fn material_index_at(&self, x: u32, y: u32) -> u8 {
        if self.material_indices.is_empty() {
            return 0;
        }
        let bit =
            (x + y * (self.sample_count - 1)) as usize * self.num_bits_per_material_index as usize;
        (read_bits16(&self.material_indices, bit) & self.material_bits_mask()) as u8
    }

    /// Material of cell `(x, y)`.
    pub fn material_at(&self, x: u32, y: u32) -> &MaterialRef {
        match self.materials.len() {
            0 => default_material(),
            1 => &self.materials[0],
            _ => &self.materials[self.material_index_at(x, y) as usize],
        }
    }

    /// Writes the material indices of `size_x * size_y` cells starting at `(x, y)` into `out`
    /// with rows `stride` apart (all 0 when the field stores no indices).
    pub fn get_materials(
        &self,
        x: u32,
        y: u32,
        size_x: u32,
        size_y: u32,
        out: &mut [u8],
        stride: usize,
    ) {
        for row in 0..size_y {
            for col in 0..size_x {
                out[row as usize * stride + col as usize] =
                    self.material_index_at(x + col, y + row);
            }
        }
    }

    /// Sets the material indices of `size_x * size_y` cells starting at `(x, y)` from
    /// `indices` (rows `stride` apart). With `material_list`, indices refer to it and its
    /// materials are added to the field's list. False when that exceeds 256 materials.
    #[allow(clippy::too_many_arguments)]
    pub fn set_materials(
        &mut self,
        x: u32,
        y: u32,
        size_x: u32,
        size_y: u32,
        indices: &[u8],
        stride: usize,
        material_list: Option<&[MaterialRef]>,
    ) -> bool {
        if size_x == 0 || size_y == 0 {
            return true;
        }
        let cells = self.sample_count - 1;
        assert!(x + size_x <= cells && y + size_y <= cells);
        let remap: Vec<u8> = match material_list {
            Some(list) => {
                let mut remap = Vec::with_capacity(list.len());
                for m in list {
                    match self.materials.iter().position(|e| Arc::ptr_eq(e, m)) {
                        Some(i) => remap.push(i as u8),
                        None if self.materials.len() >= MAX_HEIGHT_FIELD_MATERIALS => return false,
                        None => {
                            remap.push(self.materials.len() as u8);
                            self.materials.push(m.clone());
                        }
                    }
                }
                remap
            }
            None => (0..self.materials.len()).map(|i| i as u8).collect(),
        };
        if self.materials.len() <= 1 {
            return true;
        }

        let new_bits = 32 - (self.materials.len() as u32 - 1).leading_zeros();
        if new_bits > self.num_bits_per_material_index {
            let mut all = vec![0u8; (cells * cells) as usize];
            self.get_materials(0, 0, cells, cells, &mut all, cells as usize);
            self.num_bits_per_material_index = new_bits;
            self.store_material_indices(&all);
        }
        let bits = self.num_bits_per_material_index as usize;
        let mask = self.material_bits_mask();
        for row in 0..size_y {
            for col in 0..size_x {
                let m = remap[indices[row as usize * stride + col as usize] as usize];
                let bit = ((x + col) + (y + row) * cells) as usize * bits;
                write_bits16(&mut self.material_indices, bit, mask, u16::from(m));
            }
        }
        true
    }

    fn triangle(&self, id: SubShapeId) -> [Vec3A; 3] {
        let (x, y, t) = self.sub_shape_coordinates(id);
        let v2 = self.position(x + 1, y + 1);
        if t == 0 {
            [self.position(x, y), self.position(x, y + 1), v2]
        } else {
            [self.position(x, y), v2, self.position(x + 1, y)]
        }
    }
}

impl WalkTriangles for HeightFieldShape {
    fn walk_triangles<V: TriangleVisitor>(&self, id_creator: SubShapeIdCreator, visitor: &mut V) {
        if self.height_samples.is_empty() {
            return;
        }
        let n = self.sample_count;
        let bs = self.block_size;
        let bs1 = (bs + 1) as usize;
        let num_blocks = self.num_blocks();
        let max_level = max_level(num_blocks);
        let max_stride = (num_blocks + 1) >> 1;
        let (rb_offset, rb_stride) = self.finest_range_blocks();
        let (o, s) = (self.offset, self.scale);
        let splat = Vec4::splat;

        let mut vertices = [Vec3A::ZERO; 81];
        let mut holes = [true; 81];
        let mut stack = [(0u32, 0.0f32); STACK_SIZE];
        stack[0] = (0, -f32::MAX);
        let mut top = 0;
        loop {
            let properties = stack[top].0;
            let x = properties & MASK_BITS_XY;
            let y = (properties >> NUM_BITS_XY) & MASK_BITS_XY;
            let level = properties >> LEVEL_SHIFT;
            if level >= max_level {
                // Decompress the block and the first row and column of its neighbours.
                let (min_x, mut max_x, min_y, mut max_y) =
                    (x * bs, x * bs + bs, y * bs, y * bs + bs);
                let mut fill =
                    |bx: u32, by: u32, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
                        let (bo, bsc) = self.block_offset_and_scale(bx, by, rb_offset, rb_stride);
                        for vy in ys {
                            for vx in xs.clone() {
                                let i = (vy - min_y) as usize * bs1 + (vx - min_x) as usize;
                                (vertices[i], holes[i]) = self.position_in_block(vx, vy, bo, bsc);
                            }
                        }
                    };
                fill(x, y, min_x..max_x, min_y..max_y);
                let has_right = x < num_blocks - 1;
                let has_below = y < num_blocks - 1;
                if has_right {
                    fill(x + 1, y, max_x..max_x + 1, min_y..max_y);
                }
                if has_below {
                    fill(x, y + 1, min_x..max_x, max_y..max_y + 1);
                    if has_right {
                        fill(x + 1, y + 1, max_x..max_x + 1, max_y..max_y + 1);
                    }
                }
                // Without a next block there is one triangle less in that direction.
                if !has_right {
                    max_x -= 1;
                }
                if !has_below {
                    max_y -= 1;
                }

                // One more subdivision: 4 quarter blocks (min x, min y, triangles in x, in y).
                let half = bs >> 1;
                let size_x = max_x - min_x - half;
                let size_y = max_y - min_y - half;
                let quarters = [
                    (0, 0, half, half),
                    (half, 0, size_x, half),
                    (0, half, half, size_y),
                    (half, half, size_x, size_y),
                ];
                let mut bmin = [Vec3A::splat(LARGE_FLOAT); 4];
                let mut bmax = [Vec3A::splat(-LARGE_FLOAT); 4];
                for (q, &(qx, qy, nx, ny)) in quarters.iter().enumerate() {
                    for vy in qy..=qy + ny {
                        for vx in qx..=qx + nx {
                            let i = vy as usize * bs1 + vx as usize;
                            if !holes[i] {
                                bmin[q] = bmin[q].min(vertices[i]);
                                bmax[q] = bmax[q].max(vertices[i]);
                            }
                        }
                    }
                }
                let axis = |v: &[Vec3A; 4], a: usize| Vec4::new(v[0][a], v[1][a], v[2][a], v[3][a]);
                let bounds = Bounds4 {
                    min_x: axis(&bmin, 0),
                    min_y: axis(&bmin, 1),
                    min_z: axis(&bmin, 2),
                    max_x: axis(&bmax, 0),
                    max_y: axis(&bmax, 1),
                    max_z: axis(&bmax, 2),
                };
                visitor.draw_bounds(&bounds, true);
                let (sorted, count) =
                    sort_reverse(self.cull_invalid(visitor, &bounds), visitor.early_out());
                // Closest first.
                for &(q, distance) in sorted[..count].iter().rev() {
                    if distance >= visitor.early_out() {
                        continue;
                    }
                    let (qx, qy, nx, ny) = quarters[q as usize];
                    for cy in qy..qy + ny {
                        for cx in qx..qx + nx {
                            let i = cy as usize * bs1 + cx as usize;
                            if holes[i] || holes[i + bs1 + 1] {
                                continue;
                            }
                            let (gx, gy) = (min_x + cx, min_y + cy);
                            for t in 0..2 {
                                let v = if t == 0 {
                                    if holes[i + bs1] {
                                        continue;
                                    }
                                    [vertices[i], vertices[i + bs1], vertices[i + bs1 + 1]]
                                } else {
                                    if holes[i + 1] {
                                        continue;
                                    }
                                    [vertices[i], vertices[i + bs1 + 1], vertices[i + 1]]
                                };
                                let id = self.encode_sub_shape_id(id_creator, gx, gy, t);
                                visitor.visit_triangle(v, self.edge_flags(gx, gy, t), id);
                                if visitor.should_abort() {
                                    return;
                                }
                            }
                        }
                    }
                }
            } else {
                // The 4 children of this cell from its range block.
                let stride = (1 << level).min(max_stride);
                let block =
                    self.range_blocks[(GRID_OFFSETS[level as usize] + stride * y + x) as usize];
                let cell = bs << (max_level - level - 1);
                let last = (n - 1) as f32;
                let coord = |base: u32, d: [u32; 4]| {
                    Vec4::new(
                        (cell * (2 * base + d[0])) as f32,
                        (cell * (2 * base + d[1])) as f32,
                        (cell * (2 * base + d[2])) as f32,
                        (cell * (2 * base + d[3])) as f32,
                    )
                };
                let heights = |h: [u16; 4]| {
                    Vec4::new(
                        f32::from(h[0]),
                        f32::from(h[1]),
                        f32::from(h[2]),
                        f32::from(h[3]),
                    )
                };
                let bounds = Bounds4 {
                    min_x: splat(o.x) + splat(s.x) * coord(x, [0, 1, 0, 1]),
                    max_x: splat(o.x) + splat(s.x) * coord(x, [1, 2, 1, 2]).min(splat(last)),
                    min_y: splat(o.y) + splat(s.y) * heights(block.min),
                    max_y: splat(o.y) + splat(s.y) * heights(block.max),
                    min_z: splat(o.z) + splat(s.z) * coord(y, [0, 0, 1, 1]),
                    max_z: splat(o.z) + splat(s.z) * coord(y, [1, 1, 2, 2]).min(splat(last)),
                };
                let base = ((level + 1) << LEVEL_SHIFT) + (y << (NUM_BITS_XY + 1)) + (x << 1);
                let children = [
                    base,
                    base + 1,
                    base + (1 << NUM_BITS_XY),
                    base + (1 << NUM_BITS_XY) + 1,
                ];
                visitor.draw_bounds(&bounds, false);
                let (sorted, count) =
                    sort_reverse(self.cull_invalid(visitor, &bounds), visitor.early_out());
                assert!(top + 4 < STACK_SIZE, "height field walk too deep");
                for (k, &(i, d)) in sorted[..count].iter().enumerate() {
                    stack[top + k] = (children[i as usize], d);
                }
                top += count;
            }
            if visitor.should_abort() {
                return;
            }
            loop {
                if top == 0 {
                    return;
                }
                top -= 1;
                if stack[top].1 < visitor.early_out() {
                    break;
                }
            }
        }
    }
}

impl HeightFieldShape {
    /// The visitor's distances with boxes that hold no collision (min y > max y) removed.
    fn cull_invalid<V: TriangleVisitor>(&self, visitor: &V, bounds: &Bounds4) -> Vec4 {
        let mut d = visitor.test_bounds(bounds);
        let invalid = bounds.invalid_mask();
        for i in 0..4 {
            if invalid & (1 << i) != 0 {
                d[i] = f32::MAX;
            }
        }
        d
    }
}

impl Shape for HeightFieldShape {
    fn shape_type(&self) -> ShapeType {
        ShapeType::HeightField
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::HeightField
    }
    fn user_data(&self) -> u64 {
        self.user_data
    }
    fn set_user_data(&mut self, user_data: u64) {
        self.user_data = user_data;
    }
    fn must_be_static(&self) -> bool {
        true
    }
    fn local_bounds(&self) -> AABox {
        let last = (self.sample_count - 1) as f32;
        if self.min_sample == NO_COLLISION_VALUE_16 {
            let center = self.offset + 0.5 * self.scale * Vec3A::new(last, 0.0, last);
            return AABox::new(center, center);
        }
        AABox::new(
            self.offset + self.scale * Vec3A::new(0.0, f32::from(self.min_sample), 0.0),
            self.offset + self.scale * Vec3A::new(last, f32::from(self.max_sample), last),
        )
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        self.sub_shape_id_bits()
    }
    fn inner_radius(&self) -> f32 {
        0.0
    }
    /// A height field is always static, so it has no mass.
    fn mass_properties(&self) -> MassProperties {
        MassProperties::default()
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }
    fn material(&self, id: SubShapeId) -> &MaterialRef {
        let (x, y, _) = self.sub_shape_coordinates(id);
        self.material_at(x, y)
    }
    fn surface_normal(&self, id: SubShapeId, _local_surface_position: Vec3A) -> Vec3A {
        let (x, y, t) = self.sub_shape_coordinates(id);
        let x1y1 = self.position(x, y);
        let x2y2 = self.position(x + 1, y + 1);
        let normal = if t == 0 {
            let x1y2 = self.position(x, y + 1);
            (x2y2 - x1y2).cross(x1y1 - x1y2)
        } else {
            let x2y1 = self.position(x + 1, y);
            (x1y1 - x2y1).cross(x2y2 - x2y1)
        };
        normal.normalize()
    }
    fn supporting_face(
        &self,
        id: SubShapeId,
        _direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        let mut v = self.triangle(id);
        if scale_helpers::is_inside_out(scale) {
            v.swap(1, 2);
        }
        let transform = *com_transform * Affine3A::from_scale(scale.into());
        out.clear();
        for p in v {
            out.push(transform.transform_point3a(p));
        }
    }
    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        triangle_queries::cast_ray(self, ray, id_creator, hit)
    }
    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        triangle_queries::cast_ray_with_collector(
            self, ray, settings, id_creator, collector, filter,
        );
    }
    /// A height field has no volume, so no point is inside it.
    fn collide_point(
        &self,
        _: Vec3A,
        _: SubShapeIdCreator,
        _: &mut CollidePointCollector,
        _: &dyn ShapeFilter,
    ) {
    }
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        triangle_queries::collide_soft_body_vertices(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }
    /// Culls per quarter block, so triangles near `bounds` are returned too.
    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        triangle_queries::get_triangles(self, bounds, position_com, rotation, scale, sink);
    }
    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: size_of::<Self>()
                + self.materials.len() * size_of::<MaterialRef>()
                + self.range_blocks.len() * size_of::<RangeBlock>()
                + self.height_samples.len()
                + self.active_edges.len()
                + self.material_indices.len(),
            num_triangles: if self.height_samples.is_empty() {
                0
            } else {
                2 * (self.sample_count - 1) * (self.sample_count - 1)
            },
        }
    }
    fn volume(&self) -> f32 {
        0.0
    }
}

pub(crate) fn register(table: &mut DispatchTable) {
    triangle_queries::register::<HeightFieldShape>(table, ShapeSubType::HeightField);
}
