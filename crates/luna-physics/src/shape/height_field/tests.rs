use std::ops::ControlFlow;

use super::*;
use crate::collision::{
    AllHitCollector, ClosestHitCollector, CollideShapeSettings, DefaultShapeFilter, ShapeCast,
    ShapeCastSettings, cast_shape_vs_shape_world_space, collide_shape_vs_shape,
};
use crate::material::PhysicsMaterialSimple;
use crate::math::is_close;
use crate::shape::SphereShape;
use crate::test_util::TestRandom;

fn v(x: f32, y: f32, z: f32) -> Vec3A {
    Vec3A::new(x, y, z)
}

#[track_caller]
fn assert_close(a: Vec3A, b: Vec3A, tolerance: f32) {
    assert!(is_close(a, b, tolerance * tolerance), "{a} != {b}");
}

#[track_caller]
fn assert_near(a: f32, b: f32, tolerance: f32) {
    assert!((a - b).abs() <= tolerance, "{a} != {b}");
}

fn new_materials(count: usize) -> Vec<MaterialRef> {
    (0..count)
        .map(|i| {
            Arc::new(PhysicsMaterialSimple::new(
                format!("Material {i}"),
                [i as u8, 0, 0, 255],
            )) as MaterialRef
        })
        .collect()
}

fn random_index(random: &mut TestRandom, count: usize) -> usize {
    (random.next_u64() % count as u64) as usize
}

fn flat_settings(sample_count: u32) -> HeightFieldShapeSettings {
    HeightFieldShapeSettings {
        sample_count,
        block_size: 2,
        bits_per_sample: 8,
        height_samples: vec![0.0; (sample_count * sample_count) as usize],
        ..Default::default()
    }
}

#[test]
fn invalid_settings_report_errors() {
    assert!(flat_settings(32).create().is_ok());
    let error = |settings: HeightFieldShapeSettings| HeightFieldShape::new(&settings).unwrap_err();

    for block_size in [1, 9] {
        let e = error(HeightFieldShapeSettings {
            block_size,
            ..flat_settings(32)
        });
        assert_eq!(
            e.0,
            "HeightFieldShape: Block size must be in the range [2, 8]!"
        );
    }
    for bits_per_sample in [0, MAX_BITS_PER_SAMPLE + 1] {
        let e = error(HeightFieldShapeSettings {
            bits_per_sample,
            ..flat_settings(32)
        });
        assert_eq!(
            e.0,
            "HeightFieldShape: Bits per sample must be in the range [1, 16]!"
        );
    }
    // At least 2 blocks are needed.
    assert_eq!(
        error(flat_settings(2)).0,
        "HeightFieldShape: Sample count too low!"
    );
    // The block count does not fit a range block coordinate (rejected before samples are read).
    let e = error(HeightFieldShapeSettings {
        sample_count: 2 * ((1 << NUM_BITS_XY) + 1),
        ..flat_settings(32)
    });
    assert_eq!(e.0, "HeightFieldShape: Sample count too high!");
    // X and Y do not fit a sub shape id.
    let e = error(HeightFieldShapeSettings {
        block_size: 8,
        sample_count: (1 << ((SubShapeId::MAX_BITS - 1) / 2)) + 8,
        ..flat_settings(32)
    });
    assert_eq!(
        e.0,
        "HeightFieldShape: Size exceeds the amount of available sub shape ID bits!"
    );

    let e = error(HeightFieldShapeSettings {
        materials: new_materials(257),
        ..flat_settings(32)
    });
    assert_eq!(e.0, "Supporting max 256 materials per height field");

    let mut settings = flat_settings(32);
    settings.materials = new_materials(1);
    settings.material_indices = vec![0; 31 * 31];
    settings.material_indices[10] = 1;
    assert_eq!(
        error(settings).0,
        "Material 1 is beyond material list (size: 1)"
    );

    let mut settings = flat_settings(32);
    settings.material_indices = vec![0; 31 * 31];
    assert_eq!(
        error(settings).0,
        "No materials present, mMaterialIndices should be empty"
    );

    let mut settings = flat_settings(32);
    settings.height_samples.pop();
    assert!(HeightFieldShape::new(&settings).is_err());
}

fn randomize_materials(settings: &mut HeightFieldShapeSettings, count: usize) {
    settings.materials = new_materials(count);
    if count > 1 {
        let mut random = TestRandom::new(1);
        let cells = (settings.sample_count - 1) as usize;
        settings.material_indices = (0..cells * cells)
            .map(|_| random_index(&mut random, count) as u8)
            .collect();
    }
}

/// Every sample decompresses to within `max_error` of its input, rays from above hit it, holes
/// stay holes and every cell has its material.
fn validate_positions(settings: &HeightFieldShapeSettings, max_error: f32) -> HeightFieldShape {
    let shape = HeightFieldShape::new(settings).unwrap();
    let n = settings.sample_count;
    let mut max_diff = -1.0f32;
    for y in 0..n {
        for x in 0..n {
            let ray = RayCast::new(
                settings.offset + settings.scale * v(x as f32, 100.0, y as f32),
                settings.scale.y * v(0.0, -200.0, 0.0),
            );
            let mut hit = RayCastResult::default();
            shape.cast_ray(&ray, SubShapeIdCreator::new(), &mut hit);
            let height = settings.height_samples[(y * n + x) as usize];
            if height == NO_COLLISION_VALUE {
                assert!(shape.is_no_collision(x, y));
                assert!(hit.fraction > 1.0);
                continue;
            }
            assert!(!shape.is_no_collision(x, y));
            let original = settings.offset + settings.scale * v(x as f32, height, y as f32);
            let position = shape.position(x, y);
            max_diff = max_diff.max((original - position).length());
            if x < n - 1 && y < n - 1 {
                let expected = if !settings.material_indices.is_empty() {
                    &settings.materials
                        [settings.material_indices[(y * (n - 1) + x) as usize] as usize]
                } else if let Some(m) = settings.materials.first() {
                    m
                } else {
                    default_material()
                };
                assert!(Arc::ptr_eq(expected, shape.material_at(x, y)));
            }
            // At the border the ray may or may not hit.
            if x > 0 && y > 0 && x < n - 1 && y < n - 1 {
                assert_close(ray.point_on_ray(hit.fraction), position, 1.0e-3);
            }
        }
    }
    assert!(max_diff <= max_error, "max error {max_diff} > {max_error}");
    shape
}

#[test]
fn flat_plane_with_holes_is_exact_with_one_bit() {
    let mut settings = HeightFieldShapeSettings {
        offset: v(3.0, 5.0, 7.0),
        scale: v(9.0, 13.0, 17.0),
        sample_count: 32,
        bits_per_sample: 1,
        block_size: 4,
        height_samples: vec![1.0; 32 * 32],
        ..Default::default()
    };
    let mut random = TestRandom::new(2);
    for _ in 0..10 {
        let i = random_index(&mut random, settings.height_samples.len());
        settings.height_samples[i] = NO_COLLISION_VALUE;
    }
    assert_eq!(settings.calculate_bits_per_sample_for_error(0.0), 1);
    randomize_materials(&mut settings, 256);
    validate_positions(&settings, 0.0);
}

#[test]
fn flat_plane_close_to_origin_has_no_quantization_error() {
    let mut settings = HeightFieldShapeSettings {
        sample_count: 32,
        bits_per_sample: 1,
        block_size: 4,
        height_samples: vec![1.0e-6; 32 * 32],
        ..Default::default()
    };
    assert_eq!(settings.calculate_bits_per_sample_for_error(0.0), 1);
    randomize_materials(&mut settings, 50);
    validate_positions(&settings, 0.0);
}

fn random_settings(bits_per_sample: u32, seed: u64) -> HeightFieldShapeSettings {
    let mut random = TestRandom::new(seed);
    HeightFieldShapeSettings {
        offset: v(0.3, 0.5, 0.7),
        scale: v(1.1, 1.2, 1.3),
        sample_count: 32,
        bits_per_sample,
        block_size: 4,
        height_samples: (0..32 * 32)
            .map(|_| random.range(MIN_HEIGHT, MAX_HEIGHT))
            .collect(),
        ..Default::default()
    }
}

const MIN_HEIGHT: f32 = -5.0;
const MAX_HEIGHT: f32 = 10.0;

#[test]
fn random_heights_stay_within_the_quantization_error() {
    for bits_per_sample in 1..=MAX_BITS_PER_SAMPLE {
        let mut settings = random_settings(bits_per_sample, 3);
        let max_error = 0.5 * (MAX_HEIGHT - MIN_HEIGHT) / ((1 << bits_per_sample) - 1) as f32;
        assert!(settings.calculate_bits_per_sample_for_error(max_error) <= bits_per_sample);
        randomize_materials(&mut settings, 1);
        let range = settings.scale.y * (MAX_HEIGHT - MIN_HEIGHT);
        validate_positions(&settings, range / ((1 << bits_per_sample) - 1) as f32);
    }
}

#[test]
fn all_holes_store_nothing() {
    let mut settings = HeightFieldShapeSettings {
        sample_count: 32,
        height_samples: vec![NO_COLLISION_VALUE; 32 * 32],
        ..Default::default()
    };
    assert_eq!(settings.calculate_bits_per_sample_for_error(0.0), 1);
    randomize_materials(&mut settings, 50);
    let shape = validate_positions(&settings, 0.0);
    let stats = shape.stats();
    assert_eq!(stats.num_triangles, 0);
    assert_eq!(stats.size_bytes, size_of::<HeightFieldShape>());
}

#[test]
fn get_heights_returns_the_samples_and_holes() {
    const N: u32 = 32;
    const HOLE: usize = 10;
    let mut settings = random_settings(8, 4);
    settings.height_samples[HOLE] = NO_COLLISION_VALUE;
    let shape = HeightFieldShape::new(&settings).unwrap();
    let expected = |i: usize| settings.offset.y + settings.scale.y * settings.height_samples[i];

    let mut heights = vec![0.0; (N * N) as usize];
    shape.get_heights(0, 0, N, N, &mut heights, N as usize);
    for (i, &h) in heights.iter().enumerate() {
        if i == HOLE {
            assert_eq!(h, NO_COLLISION_VALUE);
        } else {
            assert_near(h, expected(i), 0.05);
        }
    }

    // Random data gains nothing from the per block ranges, so the bits per sample bound the error.
    let tolerance = (MAX_HEIGHT - MIN_HEIGHT) / ((1 << settings.bits_per_sample) - 2) as f32;
    let (sx, sy, cx, cy) = (4, 8, 16, 8);
    let mut heights = vec![0.0; (cx * cy) as usize];
    shape.get_heights(sx, sy, cx, cy, &mut heights, cx as usize);
    for y in 0..cy {
        for x in 0..cx {
            let i = ((sy + y) * N + sx + x) as usize;
            assert_near(heights[(y * cx + x) as usize], expected(i), tolerance);
        }
    }
}

#[test]
fn set_heights_changes_only_the_region_and_requantizes_its_neighbours() {
    const N: u32 = 32;
    let mut settings = random_settings(8, 5);
    settings.min_height_value = MIN_HEIGHT;
    settings.max_height_value = MAX_HEIGHT;
    let mut shape = HeightFieldShape::new(&settings).unwrap();
    let mut original = vec![0.0; (N * N) as usize];
    shape.get_heights(0, 0, N, N, &mut original, N as usize);

    let (sx, sy, cx, cy) = (4u32, 16u32, 16u32, 8u32);
    let mut random = TestRandom::new(6);
    let mut patch: Vec<f32> = (0..cx * cy)
        .map(|_| random.range(MIN_HEIGHT, MAX_HEIGHT))
        .collect();
    let hole = ((sy + 1) * N + sx + 2) as usize;
    patch[(cx + 2) as usize] = NO_COLLISION_VALUE;
    shape.set_heights(
        sx,
        sy,
        cx,
        cy,
        &patch,
        cx as usize,
        DEFAULT_ACTIVE_EDGE_COS_THRESHOLD_ANGLE,
    );

    let tolerance = (MAX_HEIGHT - MIN_HEIGHT) / ((1 << settings.bits_per_sample) - 2) as f32;
    let mut heights = vec![0.0; (N * N) as usize];
    shape.get_heights(0, 0, N, N, &mut heights, N as usize);
    let bs = settings.block_size;
    for y in 0..N {
        for x in 0..N {
            let i = (y * N + x) as usize;
            if i == hole {
                assert_eq!(heights[i], NO_COLLISION_VALUE);
            } else if (sx..sx + cx).contains(&x) && (sy..sy + cy).contains(&y) {
                assert_near(
                    heights[i],
                    patch[((y - sy) * cx + x - sx) as usize],
                    tolerance,
                );
            } else if (sx - bs..sx + cx).contains(&x) && (sy - bs..sy + cy).contains(&y) {
                // Not modified, but quantized again.
                assert_near(heights[i], original[i], tolerance);
            } else {
                assert_eq!(heights[i], original[i]);
            }
        }
    }
}

#[test]
fn set_heights_with_a_non_power_of_2_block_count_keeps_every_cell_colliding() {
    // 10 blocks per side: the finest range level has a different stride than the coarser ones.
    const N: u32 = 20;
    let settings = HeightFieldShapeSettings {
        min_height_value: 0.0,
        max_height_value: 200.0,
        ..flat_settings(N)
    };
    let mut shape = HeightFieldShape::new(&settings).unwrap();
    let (sx, sy, cx, cy) = (0, 16, 6, 4);
    shape.set_heights(
        sx,
        sy,
        cx,
        cy,
        &[100.0; 24],
        cx as usize,
        DEFAULT_ACTIVE_EDGE_COS_THRESHOLD_ANGLE,
    );
    let mut heights = vec![0.0; (N * N) as usize];
    shape.get_heights(0, 0, N, N, &mut heights, N as usize);

    // A sphere dipping 0.25 below the highest corner of a cell; its bounds only overlap the range
    // of the node it is really above.
    let radius = 0.5;
    let sphere = SphereShape::new(radius);
    let collides = |x: u32, y: u32| {
        let h = |x: u32, y: u32| heights[(y * N + x) as usize];
        let top = h(x, y)
            .max(h(x + 1, y))
            .max(h(x, y + 1))
            .max(h(x + 1, y + 1));
        let position = v(x as f32 + 0.5, top + radius - 0.25, y as f32 + 0.5);
        let mut collector = AllHitCollector::new();
        collide_shape_vs_shape(
            &sphere,
            &shape,
            Vec3A::ONE,
            Vec3A::ONE,
            &Affine3A::from_translation(position.into()),
            &Affine3A::IDENTITY,
            SubShapeIdCreator::new(),
            SubShapeIdCreator::new(),
            &CollideShapeSettings::default(),
            &mut collector,
            &DefaultShapeFilter,
        );
        !collector.hits.is_empty()
    };
    for y in 0..N - 1 {
        for x in 0..N - 1 {
            // Skip the raised rectangle and the cells connecting to it.
            if x < sx + cx && y + 1 >= sy {
                continue;
            }
            assert!(collides(x, y), "cell ({x}, {y})");
        }
    }
    assert!(collides(sx + 1, sy + 1));
}

#[test]
fn several_materials_without_indices_give_every_cell_the_first() {
    let m = new_materials(3);
    let mut settings = flat_settings(8);
    settings.materials = m.clone();
    let shape = HeightFieldShape::new(&settings).unwrap();
    assert!(Arc::ptr_eq(shape.material_at(3, 4), &m[0]));
}

#[test]
fn set_materials_adds_materials_and_updates_cells() {
    const N: u32 = 32;
    const CELLS: u32 = N - 1;
    let m = new_materials(6);
    let mut settings = flat_settings(N);
    settings.block_size = 4;
    settings.materials = vec![m[0].clone()];
    settings.material_indices = vec![0; (CELLS * CELLS) as usize];
    let mut shape = HeightFieldShape::new(&settings).unwrap();
    let mut state = vec![m[0].clone(); (CELLS * CELLS) as usize];

    let check = |shape: &HeightFieldShape, state: &[MaterialRef]| {
        let mut indices = vec![0u8; (CELLS * CELLS) as usize];
        shape.get_materials(0, 0, CELLS, CELLS, &mut indices, CELLS as usize);
        for (i, &index) in indices.iter().enumerate() {
            assert!(Arc::ptr_eq(
                &state[i],
                &shape.material_list()[index as usize]
            ));
        }
    };
    check(&shape, &state);

    let mut update = |shape: &mut HeightFieldShape,
                      (x0, y0, sx, sy): (u32, u32, u32, u32),
                      list: Option<&[MaterialRef]>| {
        let current = list.map_or_else(|| shape.material_list().to_vec(), <[_]>::to_vec);
        let mut random = TestRandom::new(7);
        let mut patch = vec![0u8; (sx * sy) as usize];
        for y in 0..sy {
            for x in 0..sx {
                let index = random_index(&mut random, current.len());
                patch[(y * sx + x) as usize] = index as u8;
                state[((y0 + y) * CELLS + x0 + x) as usize] = current[index].clone();
            }
        }
        assert!(shape.set_materials(x0, y0, sx, sy, &patch, sx as usize, list));
        check(shape, &state);
    };
    let pick = |indices: &[usize]| indices.iter().map(|&i| m[i].clone()).collect::<Vec<_>>();
    update(&mut shape, (4, 16, 16, 8), Some(&pick(&[1, 0])));
    update(&mut shape, (8, 16, 16, 8), Some(&pick(&[0, 2])));
    update(&mut shape, (8, 8, 16, 8), Some(&pick(&[0, 1, 2, 3])));
    update(&mut shape, (0, 0, 30, 30), Some(&pick(&[0, 1, 4, 2, 3])));
    update(&mut shape, (1, 1, 30, 30), Some(&pick(&[4, 3, 0, 1, 2, 5])));
    update(&mut shape, (2, 5, 10, 15), None);

    for y in 0..CELLS {
        for x in 0..CELLS {
            assert!(Arc::ptr_eq(
                shape.material_at(x, y),
                &state[(y * CELLS + x) as usize]
            ));
        }
    }
}

/// A smooth field with one hole whose triangles are known analytically.
struct SinCosHeightField {
    settings: HeightFieldShapeSettings,
    shape: HeightFieldShape,
}

const HOLE: (u32, u32) = (10, 13);

impl SinCosHeightField {
    fn new(sample_count: u32) -> Self {
        let mut height_samples = Vec::new();
        for y in 0..sample_count {
            for x in 0..sample_count {
                height_samples.push(if (x, y) == HOLE {
                    NO_COLLISION_VALUE
                } else {
                    Self::height(x, y)
                });
            }
        }
        let settings = HeightFieldShapeSettings {
            offset: v(-20.0, 3.0, -15.0),
            scale: v(1.5, 2.0, 1.25),
            sample_count,
            block_size: 2,
            // Smallest quantization error, to compare with the analytic surface.
            bits_per_sample: MAX_BITS_PER_SAMPLE,
            height_samples,
            ..Default::default()
        };
        let shape = HeightFieldShape::new(&settings).unwrap();
        Self { settings, shape }
    }

    fn height(x: u32, y: u32) -> f32 {
        (0.3 * x as f32).sin() * (0.25 * y as f32).cos()
    }

    fn position(&self, x: u32, y: u32) -> Vec3A {
        self.settings.offset + self.settings.scale * v(x as f32, Self::height(x, y), y as f32)
    }

    /// Triangle 0 is (x, y), (x, y + 1), (x + 1, y + 1), triangle 1 is (x, y), (x + 1, y + 1),
    /// (x + 1, y); and whether it has collision (does not touch the hole).
    fn triangle(&self, x: u32, y: u32, t: u32) -> ([Vec3A; 3], bool) {
        let (x2, y2) = if t == 0 { (x, y + 1) } else { (x + 1, y) };
        let mut v = [
            self.position(x, y),
            self.position(x2, y2),
            self.position(x + 1, y + 1),
        ];
        if t == 1 {
            v.swap(1, 2);
        }
        (
            v,
            (x, y) != HOLE && (x2, y2) != HOLE && (x + 1, y + 1) != HOLE,
        )
    }

    /// Calls `f(x, y, triangle, has_collision, centroid, normal)` for every triangle.
    fn for_each_triangle(&self, mut f: impl FnMut(u32, u32, u32, bool, Vec3A, Vec3A)) {
        for y in 0..self.settings.sample_count - 1 {
            for x in 0..self.settings.sample_count - 1 {
                for t in 0..2 {
                    let ([v0, v1, v2], has_collision) = self.triangle(x, y, t);
                    let normal = (v1 - v0).cross(v2 - v0).normalize();
                    assert!(normal.y > 0.0);
                    f(x, y, t, has_collision, (v0 + v1 + v2) / 3.0, normal);
                }
            }
        }
    }

    #[track_caller]
    fn check_id(&self, id: SubShapeId, x: u32, y: u32, t: u32) {
        assert_eq!(self.shape.sub_shape_coordinates(id), (x, y, t));
    }
}

/// Power of 2 and padded sample counts.
const SAMPLE_COUNTS: [u32; 2] = [32, 33];

/// The hole removes 6 triangles.
#[track_caller]
fn check_counts(sample_count: u32, hits: u32, misses: u32) {
    assert_eq!(misses, 6);
    assert_eq!(hits, 2 * (sample_count - 1) * (sample_count - 1) - 6);
}

#[test]
fn sphere_cast_along_the_normal_hits_every_triangle_at_its_centroid() {
    const RADIUS: f32 = 0.1;
    const DISTANCE: f32 = 0.5;
    let sphere = SphereShape::new(RADIUS);
    for n in SAMPLE_COUNTS {
        let field = SinCosHeightField::new(n);
        let (mut hits, mut misses) = (0, 0);
        field.for_each_triangle(|x, y, t, has_collision, centroid, normal| {
            let start = centroid + (RADIUS + DISTANCE) * normal;
            let cast = ShapeCast::from_world_transform(
                &sphere,
                Vec3A::ONE,
                &Affine3A::from_translation(start.into()),
                -2.0 * DISTANCE * normal,
            );
            let mut collector = ClosestHitCollector::new();
            cast_shape_vs_shape_world_space(
                &cast,
                &ShapeCastSettings::default(),
                &field.shape,
                Vec3A::ONE,
                &DefaultShapeFilter,
                &Affine3A::IDENTITY,
                SubShapeIdCreator::new(),
                SubShapeIdCreator::new(),
                &mut collector,
            );
            if !has_collision {
                misses += 1;
                assert!(collector.hit.is_none());
                return;
            }
            hits += 1;
            let hit = collector.hit.unwrap();
            assert_near(hit.fraction, 0.5, 1.0e-5);
            assert_close(hit.contact_point_on1, centroid, 1.0e-5);
            assert_close(hit.contact_point_on2, centroid, 1.0e-5);
            assert_close(-hit.penetration_axis.normalize(), normal, 1.0e-4);
            assert_eq!(hit.penetration_depth, 0.0);
            field.check_id(hit.sub_shape_id2, x, y, t);
            assert!(!hit.is_back_face_hit);
        });
        check_counts(n, hits, misses);
    }
}

#[test]
fn ray_along_the_normal_hits_every_triangle_front_face_at_its_centroid() {
    for n in SAMPLE_COUNTS {
        let field = SinCosHeightField::new(n);
        let (mut hits, mut misses) = (0, 0);
        field.for_each_triangle(|x, y, t, has_collision, centroid, normal| {
            let ray = RayCast::new(centroid + normal, -2.0 * normal);
            let mut hit = RayCastResult::default();
            assert_eq!(
                field
                    .shape
                    .cast_ray(&ray, SubShapeIdCreator::new(), &mut hit),
                has_collision
            );
            let mut collector = AllHitCollector::new();
            field.shape.cast_ray_with_collector(
                &ray,
                &RayCastSettings::default(),
                SubShapeIdCreator::new(),
                &mut collector,
                &DefaultShapeFilter,
            );
            if !has_collision {
                misses += 1;
                assert!(hit.fraction > 1.0);
                assert!(collector.hits.is_empty());
                return;
            }
            hits += 1;
            // Back faces are ignored by default.
            assert_eq!(collector.hits.len(), 1);
            for h in [hit, collector.hits[0]] {
                assert_near(h.fraction, 0.5, 1.0e-5);
                field.check_id(h.sub_shape_id2, x, y, t);
                let position = ray.point_on_ray(h.fraction);
                assert_close(position, centroid, 1.0e-5);
                assert_close(
                    field.shape.surface_normal(h.sub_shape_id2, position),
                    normal,
                    1.0e-4,
                );
            }
        });
        check_counts(n, hits, misses);
    }
}

#[test]
fn points_above_a_triangle_project_onto_its_surface() {
    for n in SAMPLE_COUNTS {
        let field = SinCosHeightField::new(n);
        let (mut hits, mut misses) = (0, 0);
        field.for_each_triangle(|x, y, t, has_collision, centroid, _| {
            let projected = field
                .shape
                .project_onto_surface(centroid + v(0.0, 10.0, 0.0));
            assert_eq!(projected.is_some(), has_collision);
            if let Some((position, id)) = projected {
                hits += 1;
                assert_close(position, centroid, 1.0e-5);
                field.check_id(id, x, y, t);
            } else {
                misses += 1;
            }
        });
        check_counts(n, hits, misses);

        // Outside the field, including the padding of 33 samples.
        let (offset, scale) = (field.settings.offset, field.settings.scale);
        let (max, inside) = ((n - 1) as f32 + 0.5, 5.5);
        for (x, z) in [(-0.5, inside), (inside, -0.5), (max, inside), (inside, max)] {
            assert!(
                field
                    .shape
                    .project_onto_surface(offset + scale * v(x, 0.0, z))
                    .is_none()
            );
        }
    }
}

#[test]
fn soft_body_vertices_collide_with_the_triangle_below() {
    const DISTANCE: f32 = 0.05;
    const SHAPE_INDEX: i32 = 3;
    for n in SAMPLE_COUNTS {
        let field = SinCosHeightField::new(n);
        let mut expected = Vec::new();
        let mut vertices = Vec::new();
        field.for_each_triangle(|_, _, _, has_collision, centroid, normal| {
            expected.push((has_collision, centroid, normal));
            vertices.push(crate::soft_body::SoftBodyVertex::new(
                centroid + DISTANCE * normal,
                1.0,
            ));
        });
        field.shape.collide_soft_body_vertices(
            &Affine3A::IDENTITY,
            Vec3A::ONE,
            &mut vertices,
            SHAPE_INDEX,
        );
        for (vertex, &(has_collision, centroid, normal)) in vertices.iter().zip(&expected) {
            assert_eq!(vertex.colliding_shape_index, SHAPE_INDEX);
            assert!(vertex.largest_penetration < 0.0);
            assert!(vertex.collision_plane.signed_distance(vertex.position) > 0.0);
            if has_collision {
                assert_close(vertex.collision_plane.normal(), normal, 1.0e-4);
                assert_near(
                    vertex.collision_plane.signed_distance(centroid),
                    0.0,
                    1.0e-4,
                );
                assert_near(vertex.largest_penetration, -DISTANCE, 1.0e-4);
            }
        }
    }
}

#[test]
fn supporting_face_is_the_triangle_reversed_when_inside_out() {
    for n in SAMPLE_COUNTS {
        let field = SinCosHeightField::new(n);
        field.for_each_triangle(|x, y, t, has_collision, centroid, _| {
            if !has_collision {
                return;
            }
            let (_, id) = field
                .shape
                .project_onto_surface(centroid + v(0.0, 10.0, 0.0))
                .unwrap();
            field.check_id(id, x, y, t);
            let ([v0, v1, v2], _) = field.triangle(x, y, t);
            let mut face = SupportingFace::new();
            field
                .shape
                .supporting_face(id, Vec3A::Y, Vec3A::ONE, &Affine3A::IDENTITY, &mut face);
            assert_eq!(face.len(), 3);
            for (a, b) in face.iter().zip([v0, v1, v2]) {
                assert_close(*a, b, 1.0e-5);
            }

            let scale = v(-1.0, 2.0, 3.0);
            let transform = Affine3A::from_rotation_translation(
                Quat::from_rotation_y(0.3),
                [1.0, 2.0, 3.0].into(),
            );
            let scaled = transform * Affine3A::from_scale(scale.into());
            field
                .shape
                .supporting_face(id, Vec3A::Y, scale, &transform, &mut face);
            assert_eq!(face.len(), 3);
            for (a, b) in face.iter().zip([v0, v2, v1]) {
                assert_close(*a, scaled.transform_point3a(b), 1.0e-4);
            }
        });
    }
}

#[test]
fn clone_has_the_same_positions_and_holes() {
    for n in SAMPLE_COUNTS {
        let original = SinCosHeightField::new(n).shape;
        let clone = original.clone();
        assert_eq!(clone.sample_count(), original.sample_count());
        assert_eq!(clone.block_size(), original.block_size());
        // Includes the padding of 33 samples.
        for y in 0..original.sample_count() {
            for x in 0..original.sample_count() {
                assert_eq!(clone.is_no_collision(x, y), original.is_no_collision(x, y));
                if !original.is_no_collision(x, y) {
                    assert_eq!(clone.position(x, y), original.position(x, y));
                }
            }
        }
    }
}

#[test]
fn get_triangles_returns_the_quad_around_a_small_box() {
    const HALF_EXTENT: f32 = 0.01;
    for n in SAMPLE_COUNTS {
        let field = SinCosHeightField::new(n);
        field.for_each_triangle(|x, y, t, has_collision, centroid, _| {
            // Culling is per quad, so both triangles of the quad come back.
            let quad = [field.triangle(x, y, 0), field.triangle(x, y, 1)];
            let mut found = [false; 2];
            let mut count = 0;
            let bounds = AABox::new(
                centroid - Vec3A::splat(HALF_EXTENT),
                centroid + Vec3A::splat(HALF_EXTENT),
            );
            field.shape.get_triangles(
                &bounds,
                Vec3A::ZERO,
                Quat::IDENTITY,
                Vec3A::ONE,
                &mut |tri, _| {
                    count += 1;
                    let matched = (0..2).find(|&q| {
                        quad[q].1 && (0..3).all(|i| is_close(tri[i], quad[q].0[i], 1.0e-8))
                    });
                    let q = matched.expect("triangle outside the quad");
                    assert!(!found[q], "triangle returned twice");
                    found[q] = true;
                    ControlFlow::Continue(())
                },
            );
            if has_collision {
                assert!(found[t as usize]);
                assert_eq!(count, usize::from(quad[0].1) + usize::from(quad[1].1));
            } else {
                assert!(!found[t as usize]);
            }
        });
    }
}

#[test]
fn packed_fields_take_the_same_bytes_as_jolt() {
    // Buffer bytes (without the shape struct) and triangles measured with Jolt for the same
    // settings; 33 samples are padded to 34.
    for (n, block_size, bits_per_sample, bytes, triangles) in [
        (1024, 2, 8, 2_839_124, 2_093_058),
        (1024, 4, 8, 1_790_548, 2_093_058),
        (33, 2, 16, 5380, 2178),
    ] {
        let mut height_samples = Vec::new();
        for y in 0..n {
            for x in 0..n {
                height_samples.push(SinCosHeightField::height(x, y));
            }
        }
        let settings = HeightFieldShapeSettings {
            sample_count: n,
            block_size,
            bits_per_sample,
            height_samples,
            ..Default::default()
        };
        let stats = HeightFieldShape::new(&settings).unwrap().stats();
        assert_eq!(stats.size_bytes - size_of::<HeightFieldShape>(), bytes);
        assert_eq!(stats.num_triangles, triangles);
    }
}
