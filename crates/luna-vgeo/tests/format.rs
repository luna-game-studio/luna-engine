use luna_vgeo::{
    VgBvhNode, VgCluster, VgError, VgGroup, VgMesh, VgVertex, decode_oct_normal, encode_oct_normal,
};
use std::mem::size_of;

#[test]
fn gpu_structs_have_the_sizes_shaders_expect() {
    assert_eq!(size_of::<VgCluster>(), 64);
    assert_eq!(size_of::<VgGroup>(), 32);
    assert_eq!(size_of::<VgBvhNode>(), 32);
    assert_eq!(size_of::<VgVertex>(), 24);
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

fn one_triangle_mesh() -> VgMesh {
    let vertex = |x: f32, y: f32| VgVertex {
        position: [x, y, 0.0],
        normal_oct: 0x7fff_0000,
        uv: [x, y],
    };
    VgMesh {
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

    let mut newer = bytes.clone();
    newer[4..8].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        VgMesh::from_bytes(&newer),
        Err(VgError::UnsupportedVersion(2))
    );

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
