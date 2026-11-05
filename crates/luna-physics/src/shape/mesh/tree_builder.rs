//! Binary bounding box tree over a triangle list, built by recursive splitting.

use crate::geometry::{AABox, IndexedTriangle};
use crate::math::{Vec3, Vec3A, highest_component_index};

/// How triangles are divided over the two children of a node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BuildQuality {
    /// Surface area heuristic over binned centroids: slower to build, faster to query.
    #[default]
    FavorRuntimePerformance,
    /// Split at the mean centroid along the axis of largest spread.
    FavorBuildSpeed,
}

const INVALID: u32 = u32::MAX;

/// A tree node: either two children or a run of triangles.
#[derive(Clone, Debug)]
pub(super) struct Node {
    pub bounds: AABox,
    pub triangles_begin: u32,
    pub num_triangles: u32,
    pub child: [u32; 2],
}

impl Node {
    pub fn has_children(&self) -> bool {
        self.child[0] != INVALID
    }

    /// Expands the subtree breadth first until it has up to `n` nodes (leaves stay as they are).
    pub fn n_children<'a>(&'a self, nodes: &'a [Node], n: usize, out: &mut Vec<&'a Node>) {
        out.clear();
        if !self.has_children() {
            return;
        }
        out.push(&nodes[self.child[0] as usize]);
        out.push(&nodes[self.child[1] as usize]);
        let (mut next, mut all_leaves) = (0, true);
        while out.len() < n {
            if next >= out.len() {
                if all_leaves {
                    return;
                }
                next = 0;
                all_leaves = true;
            }
            let to_expand = out[next];
            if to_expand.has_children() {
                out.remove(next);
                out.push(&nodes[to_expand.child[0] as usize]);
                out.push(&nodes[to_expand.child[1] as usize]);
                all_leaves = false;
            } else {
                next += 1;
            }
        }
    }
}

/// The built tree: nodes (root first) and the triangles reordered so every leaf is one run.
pub(super) struct Tree {
    pub nodes: Vec<Node>,
    pub triangles: Vec<IndexedTriangle>,
}

/// Builds the tree with leaves of at most `max_triangles_per_leaf` triangles.
pub(super) fn build(
    vertices: &[Vec3],
    triangles: &[IndexedTriangle],
    max_triangles_per_leaf: u32,
    quality: BuildQuality,
) -> Tree {
    let mut builder = Builder {
        vertices,
        triangles,
        centroids: triangles.iter().map(|t| t.centroid(vertices)).collect(),
        sorted: (0..triangles.len() as u32).collect(),
        quality,
        max_triangles_per_leaf,
        nodes: Vec::with_capacity(2 * triangles.len()),
        out_triangles: Vec::with_capacity(triangles.len()),
    };
    builder.build_internal(0, triangles.len());
    Tree {
        nodes: builder.nodes,
        triangles: builder.out_triangles,
    }
}

struct Builder<'a> {
    vertices: &'a [Vec3],
    triangles: &'a [IndexedTriangle],
    centroids: Vec<Vec3A>,
    /// Triangle indices, partitioned in place while splitting.
    sorted: Vec<u32>,
    quality: BuildQuality,
    max_triangles_per_leaf: u32,
    nodes: Vec<Node>,
    out_triangles: Vec<IndexedTriangle>,
}

impl Builder<'_> {
    fn build_internal(&mut self, begin: usize, end: usize) -> u32 {
        let node_index = self.nodes.len() as u32;
        self.nodes.push(Node {
            bounds: AABox::EMPTY,
            triangles_begin: 0,
            num_triangles: 0,
            child: [INVALID; 2],
        });
        if end - begin > self.max_triangles_per_leaf as usize {
            // Overlapping or intersecting triangles may not split; halve them arbitrarily.
            let middle = self.split(begin, end).unwrap_or(begin + (end - begin) / 2);
            let left = self.build_internal(begin, middle);
            let right = self.build_internal(middle, end);
            let mut bounds = self.nodes[left as usize].bounds;
            bounds.encapsulate_box(&self.nodes[right as usize].bounds);
            let node = &mut self.nodes[node_index as usize];
            node.child = [left, right];
            node.bounds = bounds;
        } else {
            let mut bounds = AABox::EMPTY;
            let triangles_begin = self.out_triangles.len() as u32;
            for &t in &self.sorted[begin..end] {
                let tri = self.triangles[t as usize];
                for i in tri.idx {
                    bounds.encapsulate(self.vertices[i as usize].into());
                }
                self.out_triangles.push(tri);
            }
            let node = &mut self.nodes[node_index as usize];
            node.bounds = bounds;
            node.triangles_begin = triangles_begin;
            node.num_triangles = (end - begin) as u32;
        }
        node_index
    }

    /// The index that divides `begin..end` in two non empty halves, if a split was found.
    fn split(&mut self, begin: usize, end: usize) -> Option<usize> {
        let (dimension, value) = match self.quality {
            BuildQuality::FavorRuntimePerformance => self.binning_split(begin, end)?,
            BuildQuality::FavorBuildSpeed => self.mean_split(begin, end),
        };
        // Partition: centroids below the split value go left.
        let (mut start, mut stop) = (begin, end);
        let c = |s: &Self, i: usize| s.centroids[s.sorted[i] as usize][dimension];
        while start < stop {
            while start < stop && c(self, start) < value {
                start += 1;
            }
            while start < stop && c(self, stop - 1) >= value {
                stop -= 1;
            }
            if start < stop {
                stop -= 1;
                self.sorted.swap(start, stop);
                start += 1;
            }
        }
        (start > begin && start < end).then_some(start)
    }

    fn mean_split(&self, begin: usize, end: usize) -> (usize, f32) {
        let count = (end - begin) as f32;
        let ids = &self.sorted[begin..end];
        let mean = ids
            .iter()
            .map(|&t| self.centroids[t as usize])
            .sum::<Vec3A>()
            * (1.0 / count);
        let deviation = ids
            .iter()
            .map(|&t| {
                let d = self.centroids[t as usize] - mean;
                d * d
            })
            .sum::<Vec3A>()
            * (1.0 / count);
        let dimension = highest_component_index(deviation);
        (dimension, mean[dimension])
    }

    /// Surface area heuristic over 8 to 128 bins per axis (about 6 triangles per bin).
    fn binning_split(&self, begin: usize, end: usize) -> Option<(usize, f32)> {
        const MIN_SIZE: f32 = 1.0e-5;
        #[derive(Clone, Copy)]
        struct Bin {
            bounds: AABox,
            min_centroid: f32,
            num_triangles: u32,
        }
        let ids = &self.sorted[begin..end];
        let mut centroid_bounds = AABox::EMPTY;
        for &t in ids {
            centroid_bounds.encapsulate(self.centroids[t as usize]);
        }
        let bounds_min = centroid_bounds.min;
        let bounds_size = (centroid_bounds.max - bounds_min).max(Vec3A::splat(MIN_SIZE));
        let num_bins = (ids.len() as u32 / 6).clamp(8, 128) as usize;

        let mut bins = [[Bin {
            bounds: AABox::EMPTY,
            min_centroid: 0.0,
            num_triangles: 0,
        }; 128]; 3];
        for (dim, dim_bins) in bins.iter_mut().enumerate() {
            for (b, bin) in dim_bins[..num_bins].iter_mut().enumerate() {
                bin.min_centroid =
                    bounds_min[dim] + bounds_size[dim] * (b + 1) as f32 / num_bins as f32;
            }
        }
        for &t in ids {
            let centroid = self.centroids[t as usize];
            let mut triangle_bounds = AABox::EMPTY;
            for i in self.triangles[t as usize].idx {
                triangle_bounds.encapsulate(self.vertices[i as usize].into());
            }
            let bin_f = (centroid - bounds_min) / bounds_size * num_bins as f32;
            for (dim, dim_bins) in bins.iter_mut().enumerate() {
                let bin = &mut dim_bins[(bin_f[dim] as usize).min(num_bins - 1)];
                bin.bounds.encapsulate_box(&triangle_bounds);
                bin.min_centroid = bin.min_centroid.min(centroid[dim]);
                bin.num_triangles += 1;
            }
        }

        let (mut best_cost, mut best) = (f32::MAX, None);
        for (dim, dim_bins) in bins.iter().enumerate() {
            if bounds_size[dim] <= MIN_SIZE {
                continue;
            }
            let dim_bins = &dim_bins[..num_bins];
            // Cost of splitting left of bin b: everything before it vs it and everything after.
            let mut right = vec![(AABox::EMPTY, 0u32); num_bins];
            let mut acc = (AABox::EMPTY, 0);
            for b in (0..num_bins).rev() {
                acc.0.encapsulate_box(&dim_bins[b].bounds);
                acc.1 += dim_bins[b].num_triangles;
                right[b] = acc;
            }
            let mut left = (AABox::EMPTY, 0);
            for b in 0..num_bins {
                if b > 0 {
                    let cost = left.0.surface_area() * left.1 as f32
                        + right[b].0.surface_area() * right[b].1 as f32;
                    if cost < best_cost {
                        best_cost = cost;
                        best = Some((dim, dim_bins[b].min_centroid));
                    }
                }
                left.0.encapsulate_box(&dim_bins[b].bounds);
                left.1 += dim_bins[b].num_triangles;
            }
        }
        best
    }
}
