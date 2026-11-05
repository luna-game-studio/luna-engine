use super::*;
use crate::collision::{AllHitCollector, DefaultShapeFilter, RayCast, RayCastResult};
use crate::geometry::Triangle;
use crate::material::PhysicsMaterialSimple;
use crate::math::{Quat, Vec3};
use crate::serialize::{IdToMaterialMap, MaterialToIdMap};
use crate::stream::StreamReader;

fn red() -> MaterialRef {
    Arc::new(PhysicsMaterialSimple::new("Red", [255, 0, 0, 255]))
}

fn blue() -> MaterialRef {
    Arc::new(PhysicsMaterialSimple::new("Blue", [0, 0, 255, 255]))
}

fn sphere_hull_points(radius: f32) -> Vec<Vec3A> {
    let mut points = vec![Vec3A::new(0.0, radius, 0.0), Vec3A::new(0.0, -radius, 0.0)];
    for t in 1..8 {
        for p in 0..12 {
            let (theta, phi) = (PI * t as f32 / 8.0, 2.0 * PI * p as f32 / 12.0);
            points.push(
                Vec3A::new(
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    theta.sin() * phi.sin(),
                ) * radius,
            );
        }
    }
    points
}

use crate::math::PI;

fn mesh_shape(material: MaterialRef) -> ShapeRef {
    let mut triangles = Vec::new();
    let (n, s) = (6, 0.5);
    for z in 0..n {
        for x in 0..n {
            let (fx, fz) = (s * x as f32 - 1.5, s * z as f32 - 1.5);
            let y = 0.1 * (x * z) as f32;
            let m = ((x + z) % 2) as u32;
            triangles.push(
                Triangle::new(
                    Vec3::new(fx, y, fz),
                    Vec3::new(fx, y, fz + s),
                    Vec3::new(fx + s, y, fz + s),
                )
                .with_material(m, 0),
            );
            triangles.push(
                Triangle::new(
                    Vec3::new(fx, y, fz),
                    Vec3::new(fx + s, y, fz + s),
                    Vec3::new(fx + s, y, fz),
                )
                .with_material(m, 0),
            );
        }
    }
    MeshShapeSettings::from_triangles(&triangles, vec![material, blue()])
        .create()
        .unwrap()
}

fn height_field_shape(material: MaterialRef) -> ShapeRef {
    let n = 16;
    let samples: Vec<f32> = (0..n * n)
        .map(|i| {
            if i == 40 {
                NO_COLLISION_VALUE
            } else {
                ((i % n) as f32 * 0.3).sin() + ((i / n) as f32 * 0.2).cos()
            }
        })
        .collect();
    let mut settings = HeightFieldShapeSettings::new(
        &samples,
        Vec3A::new(-4.0, 0.0, -4.0),
        Vec3A::new(0.5, 1.0, 0.5),
        n as u32,
    );
    settings.materials = vec![material, blue()];
    settings.material_indices = (0..(n - 1) * (n - 1)).map(|i| (i % 2) as u8).collect();
    settings.user_data = 99;
    settings.create().unwrap()
}

/// One shape of every built-in type, with materials and user data.
pub(crate) fn all_shapes() -> Vec<ShapeRef> {
    let mut shapes: Vec<ShapeRef> = Vec::new();
    let mut sphere = SphereShapeSettings::new(0.75);
    sphere.material = Some(red());
    sphere.density = 500.0;
    sphere.user_data = 1;
    shapes.push(sphere.create().unwrap());
    let mut box_shape = BoxShapeSettings::new(Vec3A::new(1.0, 2.0, 3.0));
    box_shape.convex_radius = 0.1;
    box_shape.material = Some(blue());
    shapes.push(box_shape.create().unwrap());
    shapes.push(CapsuleShapeSettings::new(1.0, 0.5).create().unwrap());
    shapes.push(
        TaperedCapsuleShapeSettings::new(1.0, 0.75, 0.25)
            .create()
            .unwrap(),
    );
    shapes.push(CylinderShapeSettings::new(1.0, 0.5).create().unwrap());
    let mut tapered_cylinder = TaperedCylinderShapeSettings::new(1.0, 0.5, 1.0);
    tapered_cylinder.material = Some(red());
    shapes.push(tapered_cylinder.create().unwrap());
    shapes.push(
        TriangleShapeSettings::new(Vec3A::ZERO, Vec3A::new(1.0, 0.0, 0.0), Vec3A::Z)
            .create()
            .unwrap(),
    );
    let mut hull = ConvexHullShapeSettings::new(sphere_hull_points(2.0));
    hull.material = Some(red());
    shapes.push(hull.create().unwrap());
    shapes.push(
        EmptyShapeSettings {
            center_of_mass: Vec3A::new(1.0, 2.0, 3.0),
            user_data: 5,
        }
        .create()
        .unwrap(),
    );
    let mut plane = PlaneShapeSettings::new(Plane::new(Vec3A::new(0.0, 0.6, 0.8), -1.0));
    plane.material = Some(blue());
    shapes.push(plane.create().unwrap());
    let inner = BoxShapeSettings::new(Vec3A::new(0.5, 1.0, 1.5))
        .create()
        .unwrap();
    shapes.push(
        ScaledShapeSettings::new(inner.clone(), Vec3A::new(2.0, -1.0, 0.5))
            .create()
            .unwrap(),
    );
    let rotation = Quat::from_axis_angle(Vec3::new(1.0, 1.0, 0.0).normalize(), 0.7);
    shapes.push(
        RotatedTranslatedShapeSettings::new(Vec3A::new(1.0, 2.0, 3.0), rotation, inner.clone())
            .create()
            .unwrap(),
    );
    shapes.push(
        OffsetCenterOfMassShapeSettings::new(Vec3A::new(0.1, -0.2, 0.3), inner.clone())
            .create()
            .unwrap(),
    );
    for mutable in [false, true] {
        let mut c = CompoundShapeSettings::default();
        for (i, shape) in shapes.iter().enumerate().take(5) {
            let child = if i % 2 == 0 {
                inner.clone()
            } else {
                shape.clone()
            };
            let p = Vec3A::new(i as f32 * 1.5, (i * i) as f32 * 0.25, -(i as f32));
            c.add_shape(p, Quat::from_rotation_y(i as f32), child, 10 + i as u32);
        }
        c.user_data = 77;
        shapes.push(if mutable {
            MutableCompoundShapeSettings(c).create().unwrap()
        } else {
            StaticCompoundShapeSettings(c).create().unwrap()
        });
    }
    shapes.push(mesh_shape(red()));
    shapes.push(height_field_shape(red()));
    shapes
}

/// Compares everything that can be observed: the full debug dump (all data, materials by
/// value), the derived properties and ray and point queries through the shape.
fn assert_same_shape(a: &dyn Shape, b: &dyn Shape) {
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
    assert_eq!(a.sub_type(), b.sub_type());
    assert_eq!(a.user_data(), b.user_data());
    assert_eq!(a.local_bounds(), b.local_bounds());
    assert_eq!(a.center_of_mass(), b.center_of_mass());
    assert_eq!(a.inner_radius(), b.inner_radius());
    assert_eq!(a.volume(), b.volume());
    assert_eq!(a.stats(), b.stats());
    assert_eq!(
        a.sub_shape_id_bits_recursive(),
        b.sub_shape_id_bits_recursive()
    );
    if !a.must_be_static() {
        assert_eq!(a.mass_properties(), b.mass_properties());
    }
    let center = a.local_bounds().center();
    for d in crate::math::unit_sphere().iter().step_by(37) {
        let ray = RayCast::new(center + 10.0 * *d, -20.0 * *d);
        let (mut ha, mut hb) = (RayCastResult::default(), RayCastResult::default());
        assert_eq!(
            a.cast_ray(&ray, SubShapeIdCreator::new(), &mut ha),
            b.cast_ray(&ray, SubShapeIdCreator::new(), &mut hb)
        );
        assert_eq!(ha.fraction, hb.fraction);
        assert_eq!(ha.sub_shape_id2, hb.sub_shape_id2);
        if ha.fraction < 1.0 {
            assert_eq!(
                a.material(ha.sub_shape_id2).debug_name(),
                b.material(hb.sub_shape_id2).debug_name()
            );
        }
        let point = center + 0.3 * *d;
        let (mut ca, mut cb) = (AllHitCollector::default(), AllHitCollector::default());
        a.collide_point(
            point,
            SubShapeIdCreator::new(),
            &mut ca,
            &DefaultShapeFilter,
        );
        b.collide_point(
            point,
            SubShapeIdCreator::new(),
            &mut cb,
            &DefaultShapeFilter,
        );
        assert_eq!(ca.hits.len(), cb.hits.len());
    }
}

fn round_trip_with_children(shapes: &[ShapeRef]) -> Vec<ShapeRef> {
    let mut out = Vec::new();
    let (mut shape_map, mut material_map) = (ShapeToIdMap::new(), MaterialToIdMap::new());
    for s in shapes {
        save_shape_with_children(s, &mut out, &mut shape_map, &mut material_map);
    }
    let mut inp = StreamReader::new(&out);
    let (mut id_to_shape, mut id_to_material) = (IdToShapeMap::new(), IdToMaterialMap::new());
    let restored = shapes
        .iter()
        .map(|_| {
            restore_shape_with_children(&mut inp, &mut id_to_shape, &mut id_to_material)
                .unwrap()
                .unwrap()
        })
        .collect();
    assert!(inp.is_eof() && !inp.is_failed());
    assert_eq!(id_to_shape.len(), shape_map.len());
    assert_eq!(id_to_material.len(), material_map.len());
    restored
}

#[test]
fn every_shape_type_round_trips_with_its_children_and_materials() {
    let shapes = all_shapes();
    let restored = round_trip_with_children(&shapes);
    for (a, b) in shapes.iter().zip(&restored) {
        assert_same_shape(&**a, &**b);
    }
}

#[test]
fn leaf_shapes_round_trip_through_their_binary_state_alone() {
    for shape in all_shapes() {
        let mut out = Vec::new();
        shape.save_binary_state(&mut out);
        let mut inp = StreamReader::new(&out);
        let mut restored = restore_shape_from_binary_state(&mut inp).unwrap();
        assert!(inp.is_eof());
        let restored = Arc::get_mut(&mut restored).unwrap();
        restored
            .restore_sub_shape_state(&shape.save_sub_shape_state())
            .unwrap();
        restored
            .restore_material_state(&shape.save_material_state())
            .unwrap();
        assert_same_shape(&*shape, restored);

        // Cut off data fails instead of producing a shape.
        let mut inp = StreamReader::new(&out[..out.len() - 1]);
        assert!(restore_shape_from_binary_state(&mut inp).is_err());
    }
}

#[test]
fn convex_hull_save_restore_keeps_its_properties() {
    let hull =
        ConvexHullShape::new(&ConvexHullShapeSettings::new(sphere_hull_points(2.0))).unwrap();
    let mut out = Vec::new();
    (&hull as &dyn Shape).save_binary_state(&mut out);
    let restored = restore_shape_from_binary_state(&mut StreamReader::new(&out)).unwrap();
    let restored = restored.downcast_ref::<ConvexHullShape>().unwrap();
    assert_eq!(restored.center_of_mass(), hull.center_of_mass());
    assert_eq!(restored.local_bounds(), hull.local_bounds());
    assert_eq!(restored.convex_radius(), hull.convex_radius());
    assert_eq!(restored.volume(), hull.volume());
    assert_eq!(restored.inner_radius(), hull.inner_radius());
    assert_eq!(
        restored.mass_properties().inertia,
        hull.mass_properties().inertia
    );
    assert_eq!(restored.planes().len(), hull.planes().len());
    assert_eq!(restored.num_points(), hull.num_points());
    for p in 0..hull.num_points() {
        assert_eq!(restored.point(p), hull.point(p));
    }
    assert_eq!(restored.num_faces(), hull.num_faces());
    for f in 0..hull.num_faces() {
        assert_eq!(restored.planes()[f], hull.planes()[f]);
        assert_eq!(
            restored.num_vertices_in_face(f),
            hull.num_vertices_in_face(f)
        );
        assert!(restored.face_vertices(f).eq(hull.face_vertices(f)));
    }
}

#[test]
fn shared_shapes_and_materials_are_written_once() {
    let red = red();
    let mut sphere = SphereShapeSettings::new(1.0);
    sphere.material = Some(red.clone());
    let sphere = sphere.create().unwrap();
    let mut c = CompoundShapeSettings::default();
    c.add_shape(Vec3A::ZERO, Quat::IDENTITY, sphere.clone(), 0);
    c.add_shape(Vec3A::X * 3.0, Quat::IDENTITY, sphere.clone(), 0);
    let compound = StaticCompoundShapeSettings(c).create().unwrap();
    let mesh = mesh_shape(red);

    let restored = round_trip_with_children(&[compound.clone(), sphere.clone(), mesh, compound]);
    let children = restored[0].as_compound().unwrap().sub_shapes();
    assert!(Arc::ptr_eq(&children[0].shape, &children[1].shape));
    assert!(Arc::ptr_eq(&children[0].shape, &restored[1]));
    assert!(Arc::ptr_eq(&restored[0], &restored[3]));
    // The sphere's material and the mesh's first material are the same object again.
    assert!(Arc::ptr_eq(
        restored[1].material(SubShapeId::default()),
        &restored[2].save_material_state()[0].clone().unwrap()
    ));
}

#[test]
fn restore_rejects_unknown_types_and_bad_ids() {
    let mut out = Vec::new();
    (&mut out as &mut dyn StreamOut).write(&0u32);
    out.push(200); // no such sub type
    out.extend_from_slice(&0u64.to_le_bytes());
    let (mut shapes, mut materials) = (IdToShapeMap::new(), IdToMaterialMap::new());
    let mut inp = StreamReader::new(&out);
    assert!(restore_shape_with_children(&mut inp, &mut shapes, &mut materials).is_err());

    let mut inp = StreamReader::new(&[3, 0, 0, 0]);
    assert!(restore_shape_with_children(&mut inp, &mut shapes, &mut materials).is_err());

    let mut inp = StreamReader::new(&[0xff, 0xff, 0xff, 0xff]);
    assert!(
        restore_shape_with_children(&mut inp, &mut shapes, &mut materials)
            .unwrap()
            .is_none()
    );
}

fn restores(shape: impl Shape) -> bool {
    let shape: ShapeRef = Arc::new(shape);
    let mut out = Vec::new();
    save_shape_with_children(
        &shape,
        &mut out,
        &mut ShapeToIdMap::new(),
        &mut MaterialToIdMap::new(),
    );
    let mut inp = StreamReader::new(&out);
    restore_shape_with_children(
        &mut inp,
        &mut IdToShapeMap::new(),
        &mut IdToMaterialMap::new(),
    )
    .is_ok()
}

fn built<T: Shape + Clone>(shape: ShapeRef) -> T {
    shape.downcast_ref::<T>().unwrap().clone()
}

#[test]
fn hulls_with_indices_out_of_range_are_rejected() {
    let hull: ConvexHullShape = built(
        ConvexHullShapeSettings::new(sphere_hull_points(1.0))
            .create()
            .unwrap(),
    );
    assert!(restores(hull.clone()));
    let mut bad_face = hull.clone();
    bad_face.points[3].faces[0] = hull.faces.len();
    assert!(!restores(bad_face));
    let mut bad_vertex = hull.clone();
    bad_vertex.vertex_idx[0] = hull.points.len() as u8;
    assert!(!restores(bad_vertex));
    let mut bad_range = hull.clone();
    bad_range.faces[0].first_vertex = u16::MAX;
    assert!(!restores(bad_range));
    let mut no_planes = hull;
    no_planes.planes.pop();
    assert!(!restores(no_planes));
}

#[test]
fn compound_trees_that_loop_or_point_outside_are_rejected() {
    let shapes = all_shapes();
    let compound: StaticCompoundShape = built(shapes[13].clone());
    assert!(restores(compound.clone()));
    let mut cycle = compound.clone();
    cycle.nodes.push(Node::default());
    cycle.nodes[0].properties[0] = 0;
    assert!(!restores(cycle));
    let mut child = compound.clone();
    child.nodes[0].properties[0] = 0x8000_0000 | 99;
    assert!(!restores(child));
    let mut bounds: MutableCompoundShape = built(shapes[14].clone());
    bounds.sub_shape_bounds.pop();
    assert!(!restores(bounds));
}

#[test]
fn meshes_whose_tree_leaves_the_buffer_or_names_missing_materials_are_rejected() {
    let mesh: MeshShape = built(mesh_shape(red()));
    assert!(restores(mesh.clone()));
    let mut cut = mesh.clone();
    cut.tree.truncate(cut.tree.len() - 8);
    assert!(!restores(cut));
    let mut root = mesh.clone();
    root.tree[24..28].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
    assert!(!restores(root));
    let mut materials = mesh;
    materials.materials.pop();
    assert!(!restores(materials));
}

#[test]
fn height_fields_whose_buffers_disagree_with_their_size_are_rejected() {
    let field: HeightFieldShape = built(height_field_shape(red()));
    assert!(restores(field.clone()));
    let mut samples = field.clone();
    samples.height_samples.pop();
    assert!(!restores(samples));
    let mut count = field.clone();
    count.sample_count *= 2;
    assert!(!restores(count));
    // Two materials take one bit per cell; with three bits every cell names material 7.
    let mut materials = field;
    materials.num_bits_per_material_index = 3;
    let cells = (materials.sample_count as usize - 1).pow(2);
    materials.material_indices = vec![0xff; (cells * 3).div_ceil(8) + 1];
    assert!(!restores(materials));
}

#[test]
fn values_a_world_cannot_use_are_rejected() {
    let mut sphere = SphereShape::new(1.0);
    sphere.radius = f32::NAN;
    assert!(!restores(sphere));
    let mut box_shape = BoxShape::new(Vec3A::ONE, 0.0);
    box_shape.half_extent.y = -1.0;
    assert!(!restores(box_shape));
    let inner: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(0.5, 1.0, 1.5), 0.05));
    assert!(restores(OffsetCenterOfMassShape::new(
        inner.clone(),
        Vec3A::new(0.1, -0.2, 0.3)
    )));
    // The inertia about a center of mass this far away cannot be inverted in single precision.
    assert!(!restores(OffsetCenterOfMassShape::new(
        inner.clone(),
        Vec3A::new(0.1, 2.0e6, 0.3)
    )));
    assert!(!restores(RotatedTranslatedShape {
        inner,
        center_of_mass: Vec3A::ZERO,
        rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 2.0),
        is_rotation_identity: false,
        user_data: 0,
    }));
}

/// A user shape: a sphere of a given radius that reports a user sub type.
#[derive(Debug)]
struct Ball {
    inner: SphereShape,
}

impl Shape for Ball {
    fn shape_type(&self) -> ShapeType {
        ShapeType::User1
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::User1
    }
    fn user_data(&self) -> u64 {
        self.inner.user_data()
    }
    fn set_user_data(&mut self, user_data: u64) {
        self.inner.set_user_data(user_data);
    }
    fn local_bounds(&self) -> AABox {
        self.inner.local_bounds()
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        0
    }
    fn inner_radius(&self) -> f32 {
        self.inner.inner_radius()
    }
    fn mass_properties(&self) -> MassProperties {
        self.inner.mass_properties()
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }
    fn material(&self, id: SubShapeId) -> &MaterialRef {
        self.inner.material(id)
    }
    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        self.inner.surface_normal(id, p)
    }
    fn cast_ray(&self, ray: &RayCast, c: SubShapeIdCreator, hit: &mut RayCastResult) -> bool {
        self.inner.cast_ray(ray, c, hit)
    }
    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &crate::collision::RayCastSettings,
        c: SubShapeIdCreator,
        collector: &mut crate::collision::CastRayCollector,
        filter: &dyn crate::collision::ShapeFilter,
    ) {
        self.inner
            .cast_ray_with_collector(ray, settings, c, collector, filter)
    }
    fn collide_point(
        &self,
        point: Vec3A,
        c: SubShapeIdCreator,
        collector: &mut crate::collision::CollidePointCollector,
        filter: &dyn crate::collision::ShapeFilter,
    ) {
        self.inner.collide_point(point, c, collector, filter)
    }
    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        self.inner
            .get_triangles(bounds, position_com, rotation, scale, sink)
    }
    fn stats(&self) -> ShapeStats {
        self.inner.stats()
    }
    fn volume(&self) -> f32 {
        self.inner.volume()
    }
}

#[test]
fn user_shapes_round_trip_through_a_registered_serializer() {
    register_shape_serializer(
        ShapeSubType::User1,
        ShapeSerializer::leaf(
            |s, out| out.write(&s.downcast_ref::<Ball>().unwrap().inner.radius()),
            |inp| {
                Ok(Box::new(Ball {
                    inner: SphereShape::new(inp.read_value()),
                }) as Box<dyn Shape>)
            },
        ),
    );
    let mut ball = Ball {
        inner: SphereShape::new(2.5),
    };
    ball.set_user_data(42);
    let ball: ShapeRef = Arc::new(ball);
    let restored = round_trip_with_children(std::slice::from_ref(&ball));
    assert_same_shape(&*ball, &*restored[0]);
}
