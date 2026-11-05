use std::ops::ControlFlow;

use super::*;
use crate::collision::{
    AllHitCollector, CollectFacesMode, CollideShapeSettings, DefaultShapeFilter,
    collide_shape_vs_shape,
};
use crate::material::PhysicsMaterialSimple;
use crate::shape::{BoxShape, StaticCompoundShapeSettings};
use crate::stream::StreamReader;
use crate::test_util::TestRandom;

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// An `n` x `n` grid of quads of size `s` centered on the origin in the XZ plane, facing up.
fn grid(n: usize, s: f32) -> Vec<Triangle> {
    let mut triangles = Vec::new();
    for z in 0..n {
        for x in 0..n {
            let (fx, fz) = (
                s * x as f32 - s * n as f32 / 2.0,
                s * z as f32 - s * n as f32 / 2.0,
            );
            triangles.push(Triangle::new(
                v(fx, 0.0, fz),
                v(fx, 0.0, fz + s),
                v(fx + s, 0.0, fz + s),
            ));
            triangles.push(Triangle::new(
                v(fx, 0.0, fz),
                v(fx + s, 0.0, fz + s),
                v(fx + s, 0.0, fz),
            ));
        }
    }
    triangles
}

fn mesh(triangles: &[Triangle]) -> MeshShape {
    MeshShape::new(&MeshShapeSettings::from_triangles(triangles, Vec::new())).unwrap()
}

#[test]
fn restored_mesh_keeps_triangles_bounds_and_ray_hits() {
    let s = 0.1;
    let triangles = grid(10, s);
    let shape = mesh(&triangles);
    let mut expected_bounds = AABox::EMPTY;
    for t in &triangles {
        for p in t.v {
            expected_bounds.encapsulate(p.into());
        }
    }

    let mut data = Vec::new();
    (&shape as &dyn Shape).save_binary_state(&mut data);
    let restored =
        crate::shape::restore_shape_from_binary_state(&mut StreamReader::new(&data)).unwrap();

    assert_eq!(restored.stats().num_triangles, triangles.len() as u32);
    assert_eq!(restored.local_bounds(), expected_bounds);
    // Through the center of a triangle.
    let ray = RayCast::new(
        Vec3A::new(0.5 * s, 1.0, 0.25 * s),
        Vec3A::new(0.0, -2.0, 0.0),
    );
    let mut hit = RayCastResult::default();
    assert!(restored.cast_ray(&ray, SubShapeIdCreator::new(), &mut hit));
    assert_eq!(hit.fraction, 0.5);
    assert_eq!(
        restored.surface_normal(hit.sub_shape_id2, ray.point_on_ray(hit.fraction)),
        Vec3A::Y
    );
}

#[test]
fn restoring_garbage_fails() {
    let restore = |data: &[u8]| {
        crate::shape::restore_shape_from_binary_state(&mut StreamReader::new(data)).is_err()
    };
    assert!(restore(&[1, 2, 3]));
    let mut data = Vec::new();
    (&mesh(&grid(2, 1.0)) as &dyn Shape).save_binary_state(&mut data);
    data.truncate(data.len() - 1);
    assert!(restore(&data));
    // A tree too short for its headers.
    let mut short = data[..9].to_vec();
    short.extend_from_slice(&4u32.to_le_bytes());
    short.extend_from_slice(&[0; 4]);
    assert!(restore(&short));
}

#[test]
fn per_triangle_user_data_is_found_through_a_compound() {
    let mut random = TestRandom::new(1);
    let mut lists: [Vec<Triangle>; 2] = Default::default();
    for x in 0..20u32 {
        for z in 0..20u32 {
            let (x1, z1) = (10.0 * x as f32, 10.0 * z as f32);
            let (x2, z2) = (x1 + 10.0, z1 + 10.0);
            let user_data = (x << 16) + z;
            lists[(random.next_u64() & 1) as usize].push(
                Triangle::new(v(x1, 0.0, z1), v(x1, 0.0, z2), v(x2, 0.0, z2))
                    .with_material(0, user_data),
            );
            lists[(random.next_u64() & 1) as usize].push(
                Triangle::new(v(x1, 0.0, z1), v(x2, 0.0, z2), v(x2, 0.0, z1))
                    .with_material(0, user_data | 0x8000_0000),
            );
        }
    }
    let mut compound_settings = StaticCompoundShapeSettings::new();
    for list in &mut lists {
        // Shuffle so the tree order differs from the input order.
        for i in (1..list.len()).rev() {
            list.swap(i, (random.next_u64() % (i as u64 + 1)) as usize);
        }
        let mut settings = MeshShapeSettings::from_triangles(list, Vec::new());
        settings.per_triangle_user_data = true;
        compound_settings.add_shape(Vec3A::ZERO, Quat::IDENTITY, settings.create().unwrap(), 0);
    }
    let compound = compound_settings.create().unwrap();

    // A box covering everything returns every triangle.
    let box_shape = BoxShape::new(Vec3A::splat(100.0), 0.05);
    let settings = CollideShapeSettings {
        collect_faces_mode: CollectFacesMode::CollectFaces,
        ..Default::default()
    };
    let mut collector = AllHitCollector::new();
    collide_shape_vs_shape(
        &box_shape,
        &*compound,
        Vec3A::ONE,
        Vec3A::ONE,
        &Affine3A::from_translation(glam::Vec3::new(100.0, 0.0, 100.0)),
        &Affine3A::IDENTITY,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &settings,
        &mut collector,
        &DefaultShapeFilter,
    );
    assert_eq!(collector.hits.len(), lists[0].len() + lists[1].len());
    for r in &collector.hits {
        let avg = r.shape2_face.iter().sum::<Vec3A>() / 30.0;
        let (x, z) = (avg.x as u32, avg.z as u32);
        let mut expected = (x << 16) + z;
        if avg.x - x as f32 > 0.5 {
            expected |= 0x8000_0000;
        }
        let (leaf, remainder) = compound.leaf_shape(r.sub_shape_id2).unwrap();
        let mesh = leaf.downcast_ref::<MeshShape>().unwrap();
        assert_eq!(mesh.triangle_user_data(remainder), expected);
    }
}

#[test]
fn points_inside_closed_meshes_hit_and_outside_miss() {
    const CUBE: [[f32; 3]; 8] = [
        [-1.0, -1.0, -1.0],
        [1.0, -1.0, -1.0],
        [-1.0, -1.0, 1.0],
        [1.0, -1.0, 1.0],
        [-1.0, 1.0, -1.0],
        [1.0, 1.0, -1.0],
        [-1.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
    ];
    const FACES: [[u32; 3]; 12] = [
        [0, 1, 3],
        [0, 3, 2],
        [4, 7, 5],
        [4, 6, 7],
        [2, 3, 6],
        [3, 7, 6],
        [1, 0, 4],
        [1, 4, 5],
        [1, 7, 3],
        [1, 5, 7],
        [0, 2, 6],
        [0, 6, 4],
    ];
    let mut random = TestRandom::new(7);
    let grid_size = 2i32;
    let mut settings = MeshShapeSettings::default();
    for x in -grid_size..=grid_size {
        for y in -grid_size..=grid_size {
            for z in -grid_size..=grid_size {
                let center = v(x as f32, y as f32, z as f32);
                let base = settings.triangle_vertices.len() as u32;
                for c in CUBE {
                    let size = v(
                        random.range(0.1, 0.3),
                        random.range(0.1, 0.3),
                        random.range(0.1, 0.3),
                    );
                    settings
                        .triangle_vertices
                        .push(center + Vec3::from(c) * size);
                }
                // Inside out cubes behave the same.
                let flip = y & 1 == 0;
                for f in FACES {
                    let (b, c) = if flip { (f[2], f[1]) } else { (f[1], f[2]) };
                    settings.indexed_triangles.push(IndexedTriangle::new(
                        base + f[0],
                        base + b,
                        base + c,
                    ));
                }
            }
        }
    }
    let shape = MeshShape::new(&settings).unwrap();
    let hits = |p: Vec3A| {
        let mut collector = AllHitCollector::new();
        shape.collide_point(
            p,
            SubShapeIdCreator::new(),
            &mut collector,
            &DefaultShapeFilter,
        );
        collector.hits.len()
    };
    let probes = [
        Vec3A::X,
        Vec3A::NEG_X,
        Vec3A::Y,
        Vec3A::NEG_Y,
        Vec3A::Z,
        Vec3A::NEG_Z,
    ];
    for x in -grid_size..=grid_size {
        for y in -grid_size..=grid_size {
            for z in -grid_size..=grid_size {
                let center = Vec3A::new(x as f32, y as f32, z as f32);
                assert_eq!(hits(center), 1, "{center}");
                for p in probes {
                    assert_eq!(hits(center + 0.4 * p), 0, "{}", center + 0.4 * p);
                }
            }
        }
    }
}

#[test]
fn invalid_meshes_report_why() {
    let error = |settings: &MeshShapeSettings| MeshShape::new(settings).unwrap_err().0;
    let quad = || {
        MeshShapeSettings::new(
            vec![
                v(0.0, 0.0, 0.0),
                v(0.0, 0.0, 1.0),
                v(1.0, 0.0, 1.0),
                v(1.0, 0.0, 0.0),
            ],
            vec![IndexedTriangle::new(0, 1, 2), IndexedTriangle::new(0, 2, 3)],
            Vec::new(),
        )
    };
    assert_eq!(
        error(&MeshShapeSettings::default()),
        "Need triangles to create a mesh shape!"
    );

    let mut s = quad();
    s.indexed_triangles[1].idx[2] = 9;
    assert_eq!(error(&s), "Vertex index 9 is beyond vertex list (size: 4)");

    let mut s = quad();
    s.indexed_triangles.push(IndexedTriangle::new(0, 1, 1));
    assert_eq!(error(&s), "Triangle 2 is degenerate!");

    let mut s = quad();
    s.indexed_triangles[1].material_index = 1;
    assert_eq!(
        error(&s),
        "No materials present, all triangles should have material index 0"
    );

    let material = || -> MaterialRef { Arc::new(PhysicsMaterialSimple::new("m", [0; 4])) };
    let mut s = quad();
    s.materials = vec![material()];
    s.indexed_triangles[1].material_index = 1;
    assert_eq!(
        error(&s),
        "Triangle material 1 is beyond material list (size: 1)"
    );

    let mut s = quad();
    s.materials = (0..33).map(|_| material()).collect();
    assert_eq!(error(&s), "Supporting max 32 materials per mesh");

    for leaf in [0, 9] {
        let mut s = quad();
        s.max_triangles_per_leaf = leaf;
        assert_eq!(error(&s), "Invalid max triangles per leaf");
    }
}

#[test]
fn sanitize_removes_degenerate_and_duplicate_triangles() {
    let s = MeshShapeSettings::new(
        vec![
            v(0.0, 0.0, 0.0),
            v(0.0, 0.0, 1.0),
            v(1.0, 0.0, 1.0),
            v(2.0, 0.0, 2.0),
        ],
        vec![
            IndexedTriangle::new(0, 1, 2),
            IndexedTriangle::new(1, 2, 0),
            IndexedTriangle::new(0, 2, 3),
        ],
        Vec::new(),
    );
    // Scanning from the back keeps the last copy of a duplicate.
    assert_eq!(s.indexed_triangles, vec![IndexedTriangle::new(1, 2, 0)]);
}

#[test]
fn every_triangle_reports_its_material_and_triangles_come_back() {
    let materials: Vec<MaterialRef> = (0..3)
        .map(|i| Arc::new(PhysicsMaterialSimple::new(format!("m{i}"), [i; 4])) as MaterialRef)
        .collect();
    let triangles: Vec<Triangle> = grid(8, 1.0)
        .into_iter()
        .enumerate()
        .map(|(i, t)| t.with_material(i as u32 % 3, 0))
        .collect();
    for quality in [
        BuildQuality::FavorRuntimePerformance,
        BuildQuality::FavorBuildSpeed,
    ] {
        for leaf in [1, 4, 8] {
            let mut settings = MeshShapeSettings::from_triangles(&triangles, materials.clone());
            settings.build_quality = quality;
            settings.max_triangles_per_leaf = leaf;
            let shape = MeshShape::new(&settings).unwrap();
            assert_eq!(shape.stats().num_triangles, 128);

            // A ray down every triangle center finds that triangle and its material.
            for t in &triangles {
                let c = t.v.iter().map(|&p| Vec3A::from(p)).sum::<Vec3A>() / 3.0;
                let mut hit = RayCastResult::default();
                let ray = RayCast::new(c + Vec3A::Y, Vec3A::new(0.0, -2.0, 0.0));
                assert!(shape.cast_ray(&ray, SubShapeIdCreator::new(), &mut hit));
                let name = shape.material(hit.sub_shape_id2).debug_name().to_string();
                assert_eq!(name, format!("m{}", t.material_index));
                let mut face = SupportingFace::new();
                shape.supporting_face(
                    hit.sub_shape_id2,
                    Vec3A::NEG_Y,
                    Vec3A::ONE,
                    &Affine3A::IDENTITY,
                    &mut face,
                );
                assert_eq!(face.len(), 3);
                assert!(face.iter().all(|p| (*p - c).length() < 1.0));
            }

            // All triangles, scaled inside out (winding flips so they keep facing up).
            let mut count = 0;
            shape.get_triangles(
                &AABox::biggest(),
                Vec3A::ZERO,
                Quat::IDENTITY,
                Vec3A::new(-1.0, 1.0, 1.0),
                &mut |tri, _| {
                    assert!((tri[1] - tri[0]).cross(tri[2] - tri[0]).y > 0.0);
                    count += 1;
                    ControlFlow::Continue(())
                },
            );
            assert_eq!(count, 128);
        }
    }
}

#[test]
fn packed_grids_take_the_same_bytes_and_id_bits_as_jolt() {
    // (quads per side, quad size, triangles, packed bytes, sub shape id bits) measured with Jolt.
    for (n, s, triangles, bytes, bits) in [
        (2, 1.0, 8, 164, 7),
        (10, 0.1, 200, 3536, 13),
        (100, 1.0, 20_000, 293_176, 19),
    ] {
        let shape = mesh(&grid(n, s));
        let stats = shape.stats();
        assert_eq!(stats.num_triangles, triangles);
        assert_eq!(stats.size_bytes - size_of::<MeshShape>(), bytes);
        assert_eq!(shape.sub_shape_id_bits_recursive(), bits);
    }
}
