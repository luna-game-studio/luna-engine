use luna_vgeo::obj;

#[test]
fn a_quad_with_texture_coordinates_and_normals_becomes_two_triangles() {
    let quad = "# a unit quad\n\
                v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n\
                vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
                vn 0 0 1\n\
                o quad\ns off\n\
                f 1/1/1 2/2/1 3/3/1 4/4/1\n";
    let mesh = obj::parse(quad).unwrap();
    // One vertex per corner of the fan (1 2 3) (1 3 4); the builder welds equal ones.
    assert_eq!(mesh.indices, [0, 1, 2, 3, 4, 5]);
    let (a, b, c, d) = ([0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]);
    assert_eq!(mesh.positions, [a, b, c, a, c, d]);
    // Texture rows run top to bottom, OBJ's v bottom to top.
    let (ta, tb, tc, td) = ([0., 1.], [1., 1.], [1., 0.], [0., 0.]);
    assert_eq!(mesh.uvs, [ta, tb, tc, ta, tc, td]);
    assert_eq!(mesh.normals, [[0., 0., 1.]; 6]);
    assert!(mesh.materials.is_empty());
}

#[test]
fn faces_without_normals_get_their_triangles_normal_and_negative_indices_count_from_the_end() {
    let tri = "v 0 0 0\nv 0 0 1\nv 1 0 0\nf -3 -2 -1\nf 1// 2// 3//\n";
    let mesh = obj::parse(tri).unwrap();
    assert_eq!(mesh.indices.len(), 6);
    assert_eq!(mesh.normals, [[0., 1., 0.]; 6]);
    assert_eq!(mesh.uvs, [[0., 0.]; 6]);
}

#[test]
fn a_bad_line_is_an_error_naming_it() {
    let err = obj::parse("v 0 0 0\nv 1 0 0\nf 1 2 3\n").unwrap_err();
    assert!(err.contains("line 3"), "{err}");
    let err = obj::parse("v 0 zero 0\n").unwrap_err();
    assert!(err.contains("line 1"), "{err}");
    let err = obj::parse("v 0 0 0\nf 1 1\n").unwrap_err();
    assert!(err.contains("line 2"), "{err}");
    assert!(obj::parse("# nothing\n").is_err(), "no triangles");
}
