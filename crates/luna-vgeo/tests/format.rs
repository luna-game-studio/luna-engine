use luna_vgeo::{
    VgBvhNode, VgCluster, VgError, VgGroup, VgMesh, VgQuantization, VgVertex, decode_oct_normal,
    encode_oct_normal,
};
use std::mem::size_of;

#[test]
fn gpu_structs_have_the_sizes_shaders_expect() {
    assert_eq!(size_of::<VgCluster>(), 64);
    assert_eq!(size_of::<VgGroup>(), 32);
    assert_eq!(size_of::<VgBvhNode>(), 32);
    assert_eq!(size_of::<VgVertex>(), 16);
}

#[test]
fn octahedral_normals_pack_axes_exactly_and_round_trip_any_direction() {
    assert_eq!(encode_oct_normal([0.0, 0.0, 1.0]), 0);
    assert_eq!(encode_oct_normal([1.0, 0.0, 0.0]), 0x0000_7fff);
    assert_eq!(encode_oct_normal([0.0, -1.0, 0.0]), 0x8001_0000);
    for n in [
        [0.3f32, -0.5, 0.81],
        [-0.2, 0.7, -0.68],
        [0.0, 0.0, -1.0],
        [-0.6, -0.6, -0.53],
    ] {
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let n = n.map(|v| v / len);
        let back = decode_oct_normal(encode_oct_normal(n));
        let dot: f32 = (0..3).map(|i| n[i] * back[i]).sum();
        assert!(dot > 0.9999, "{n:?} -> {back:?}");
    }
}

#[test]
fn quantized_positions_and_uvs_decode_within_half_a_step_of_the_source() {
    let positions = [[-2.0f32, 0.5, 3.0], [4.0, 0.5, -1.0], [0.3, 0.5, 1.7]];
    let uvs = [[0.0f32, 1.0], [0.25, -3.0], [0.9, 0.1]];
    let q = VgQuantization::covering(&positions, &uvs);
    assert_eq!(q.position_min, [-2.0, 0.5, -1.0]);
    assert_eq!(q.position_extent, [6.0, 0.0, 4.0]);
    for (p, uv) in positions.iter().zip(&uvs) {
        let v = VgVertex {
            position: q.quantize_position(*p),
            uv: q.quantize_uv(*uv),
            ..Default::default()
        };
        let (back, back_uv) = (q.position(&v), q.uv(&v));
        for k in 0..3 {
            assert!((back[k] - p[k]).abs() <= 6.0 / 65535.0, "{p:?} -> {back:?}");
        }
        for k in 0..2 {
            assert!(
                (back_uv[k] - uv[k]).abs() <= 4.0 / 65535.0,
                "{uv:?} -> {back_uv:?}"
            );
        }
    }
}

fn one_triangle_mesh() -> VgMesh {
    let quantization =
        VgQuantization::covering(&[[0.0; 3], [1.0, 1.0, 0.0]], &[[0.0; 2], [1.0; 2]]);
    let vertex = |x: f32, y: f32| VgVertex {
        position: quantization.quantize_position([x, y, 0.0]),
        normal_oct: 0x7fff_0000,
        uv: quantization.quantize_uv([x, y]),
        ..Default::default()
    };
    VgMesh {
        quantization,
        clusters: vec![VgCluster {
            vertex_count: 3,
            triangle_count: 1,
            cull_sphere: [0.5, 0.5, 0.0, 0.8],
            self_lod_sphere: [0.5, 0.5, 0.0, 0.8],
            parent_error: f32::MAX,
            ..Default::default()
        }],
        groups: vec![VgGroup {
            lod_sphere: [0.5, 0.5, 0.0, 0.8],
            parent_error: f32::MAX,
            cluster_count: 1,
            ..Default::default()
        }],
        nodes: vec![VgBvhNode {
            lod_sphere: [0.5, 0.5, 0.0, 0.8],
            max_parent_error: f32::MAX,
            ..Default::default()
        }],
        level_count: 1,
        vertices: vec![vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(0.0, 1.0)],
        triangles: vec![0, 1, 2, 0],
    }
}

#[test]
fn mesh_survives_a_bytes_round_trip() {
    let mesh = one_triangle_mesh();
    let bytes = mesh.to_bytes();
    assert_eq!(VgMesh::from_bytes(&bytes).unwrap(), mesh);
}

#[test]
fn reading_rejects_foreign_newer_and_truncated_bytes() {
    let bytes = one_triangle_mesh().to_bytes();

    let mut foreign = bytes.clone();
    foreign[0] = b'X';
    assert_eq!(VgMesh::from_bytes(&foreign), Err(VgError::BadMagic));

    for version in [1u32, 3] {
        let mut other = bytes.clone();
        other[4..8].copy_from_slice(&version.to_le_bytes());
        assert_eq!(
            VgMesh::from_bytes(&other),
            Err(VgError::UnsupportedVersion(version))
        );
    }

    assert_eq!(
        VgMesh::from_bytes(&bytes[..bytes.len() - 1]),
        Err(VgError::Truncated)
    );
    assert_eq!(VgMesh::from_bytes(&bytes[..10]), Err(VgError::Truncated));
}

#[test]
fn reading_rejects_references_outside_the_pools() {
    let corruptions: [fn(&mut VgMesh); 6] = [
        |m| m.clusters[0].vertex_count = 4,
        |m| m.clusters[0].triangle_offset = 2,
        |m| m.triangles[2] = 3,
        |m| m.clusters[0].group = 1,
        |m| m.groups[0].cluster_count = 2,
        |m| m.nodes[0].group = 1,
    ];
    for corrupt in corruptions {
        let mut mesh = one_triangle_mesh();
        corrupt(&mut mesh);
        assert!(
            matches!(
                VgMesh::from_bytes(&mesh.to_bytes()),
                Err(VgError::OutOfRange(_))
            ),
            "{mesh:?}"
        );
    }
}
