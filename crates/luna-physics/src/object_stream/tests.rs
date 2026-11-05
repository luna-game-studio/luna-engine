//! The reference engine's object stream tests, the sample assets, and files written by the
//! reference engine.

// Expected values are copied from the files with all their digits.
#![allow(clippy::excessive_precision)]

use std::sync::Arc;

use glam::{DVec3, Mat4, Quat, UVec4, Vec3, Vec3A, Vec4};

use crate::shape::ShapeSource;

use super::{
    ClassDecl, Codec, DataType, Double3, Float4, ObjectStreamError, OsClass, Pointer, ReadContext,
    Result, StreamType, TypeDecl, Value, WriteContext, os_class, os_enum, read_object,
    write_object,
};

pub(super) fn class_decls(out: &mut Vec<ClassDecl>) {
    out.push(TestSerializable::declaration());
}

/// Jolt's `DMat44`: three single precision columns and a double precision translation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DMat44 {
    columns: [Vec4; 3],
    translation: DVec3,
}

impl Default for DMat44 {
    fn default() -> Self {
        Self {
            columns: [Vec4::X, Vec4::Y, Vec4::Z],
            translation: DVec3::ZERO,
        }
    }
}

struct DMat44Codec;

impl Codec<DMat44> for DMat44Codec {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::DMat44)
    }
    fn write(m: &DMat44, _w: &mut WriteContext) -> Value {
        let mut c = [0.0; 12];
        for (i, col) in m.columns.iter().enumerate() {
            c[4 * i..4 * i + 4].copy_from_slice(&col.to_array());
        }
        Value::DMat44(c, m.translation.to_array())
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<DMat44> {
        let Value::DMat44(c, t) = v else {
            return Err(ObjectStreamError::new("not a dmat44"));
        };
        Ok(DMat44 {
            columns: [0, 1, 2].map(|i| Vec4::from_slice(&c[4 * i..4 * i + 4])),
            translation: DVec3::from_array(*t),
        })
    }
}

/// Jolt's `StaticArray<T, N>`: at most `N` elements.
struct StaticArray<const N: usize>;

impl<T: super::OsField, const N: usize> Codec<Vec<T>> for StaticArray<N> {
    fn decl() -> TypeDecl {
        <Vec<T> as super::OsField>::decl()
    }
    fn write(v: &Vec<T>, w: &mut WriteContext) -> Value {
        super::OsField::write(v, w)
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Vec<T>> {
        let v: Vec<T> = super::OsField::read(v, r)?;
        if v.len() > N {
            return Err(ObjectStreamError::new("too many elements"));
        }
        Ok(v)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum TestEnum {
    #[default]
    A,
    B,
    C,
}

os_enum!(TestEnum { A = 0, B = 1, C = 2 });

#[derive(Clone, Debug, Default, PartialEq)]
struct TestSerializableBase {
    uint8: u8,
    uint16: u16,
    int: i32,
    uint32: u32,
    uint64: u64,
    float: f32,
    double: f64,
    boolean: bool,
    float3: Vec3,
    float4: Vec4,
    double3: DVec3,
    quat: Quat,
    vec3: Vec3A,
    dvec3: DVec3,
    vec4: Vec4,
    uvec4: UVec4,
    mat44: Mat4,
    dmat44: DMat44,
    string: String,
}

os_class!(TestSerializableBase = "TestSerializableBase" {
    "mUInt8": uint8,
    "mUInt16": uint16,
    "mInt": int,
    "mUInt32": uint32,
    "mUInt64": uint64,
    "mFloat": float,
    "mDouble": double,
    "mBool": boolean,
    "mFloat3": float3,
    "mFloat4": float4 as Float4,
    "mDouble3": double3 as Double3,
    "mQuat": quat,
    "mVec3": vec3,
    "mDVec3": dvec3,
    "mVec4": vec4,
    "mUVec4": uvec4,
    "mMat44": mat44,
    "mDMat44": dmat44 as DMat44Codec,
    "mString": string,
});

#[derive(Clone, Debug, Default, PartialEq)]
struct TestSerializableBase2 {
    base2: u32,
}

os_class!(TestSerializableBase2 = "TestSerializableBase2" { "mBase2": base2 });

#[derive(Clone, Debug, Default)]
struct TestSerializable {
    base: TestSerializableBase,
    base2: TestSerializableBase2,
    test_enum: TestEnum,
    int_vector: Vec<i32>,
    bool_vector: Vec<bool>,
    float_vector: [f32; 3],
    array_of_vector: [Vec<f32>; 3],
    vector_of_vector: Vec<Vec<i32>>,
    pointer: Option<Arc<TestSerializable>>,
    reference: Option<Arc<TestSerializable>>,
    reference_const: Option<Arc<TestSerializable>>,
}

os_class!(TestSerializable = "TestSerializable" [base, base2] {
    "mEnum": test_enum,
    "mIntVector": int_vector,
    "mBoolVector": bool_vector as StaticArray<10>,
    "mFloatVector": float_vector,
    "mArrayOfVector": array_of_vector,
    "mVectorOfVector": vector_of_vector,
    "mPointer": pointer as Pointer<TestSerializable>,
    "mReference": reference,
    "mReferenceConst": reference_const,
});

fn create_test_object() -> TestSerializable {
    let test2 = Arc::new(TestSerializable {
        base: TestSerializableBase {
            float: 4.5,
            ..Default::default()
        },
        ..Default::default()
    });
    TestSerializable {
        base: TestSerializableBase {
            uint8: 0xff,
            uint16: 0xffff,
            int: -1,
            uint32: 0xf1f2f3f4,
            uint64: 0xf5f6f7f8f9fafbfc,
            float: 0.12345,
            double: f64::EPSILON,
            boolean: true,
            float3: Vec3::new(9.0, 10.0, 11.0),
            float4: Vec4::new(11.0, 9.0, 10.0, 12.0),
            double3: DVec3::new(10.0, 11.0, 12.0),
            vec3: Vec3A::new(6.0, 7.0, 8.0),
            dvec3: DVec3::new(7.0, 8.0, 9.0),
            vec4: Vec4::new(9.0, 10.0, 11.0, 12.0),
            uvec4: UVec4::new(12, 11, 9, 10),
            quat: Quat::from_axis_angle(glam::Vec3::X, 0.1234),
            mat44: Mat4::from_rotation_translation(
                Quat::from_axis_angle(glam::Vec3::Y, 0.4567),
                glam::Vec3::new(13.0, 14.0, 15.0),
            ),
            dmat44: {
                let r = glam::Mat3::from_quat(Quat::from_axis_angle(glam::Vec3::Y, 0.789));
                DMat44 {
                    columns: [
                        r.x_axis.extend(0.0),
                        r.y_axis.extend(0.0),
                        r.z_axis.extend(0.0),
                    ],
                    translation: DVec3::new(20.0, 21.0, 22.0),
                }
            },
            string: "\"test string\"".into(),
        },
        base2: TestSerializableBase2 { base2: 0x9876 },
        test_enum: TestEnum::B,
        int_vector: vec![1, 2, 3, 4, 5],
        bool_vector: vec![true, false, true],
        float_vector: [1.0, 2.0, 3.0],
        array_of_vector: [
            vec![1.0, 2.0, 3.0],
            vec![4.0, 5.0],
            vec![6.0, 7.0, 8.0, 9.0],
        ],
        vector_of_vector: vec![vec![10, 11], vec![12, 13, 14], vec![15, 16, 17, 18]],
        pointer: Some(test2.clone()),
        reference: Some(test2.clone()),
        reference_const: Some(test2),
    }
}

fn compare_objects(input: &TestSerializable, output: &TestSerializable) {
    assert_eq!(input.base, output.base);
    assert_eq!(input.base2, output.base2);
    assert_eq!(input.test_enum, output.test_enum);
    assert_eq!(input.int_vector, output.int_vector);
    assert_eq!(input.bool_vector, output.bool_vector);
    assert_eq!(input.float_vector, output.float_vector);
    assert_eq!(input.array_of_vector, output.array_of_vector);
    assert_eq!(input.vector_of_vector, output.vector_of_vector);
    let same = |a: &Option<Arc<TestSerializable>>, b: &Option<Arc<TestSerializable>>| match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    assert!(same(&output.pointer, &output.reference));
    assert!(same(&output.pointer, &output.reference_const));
    match (&input.pointer, &output.pointer) {
        (None, out) => assert!(out.is_none()),
        (Some(i), Some(o)) => {
            assert!(!Arc::ptr_eq(i, o));
            compare_objects(i, o);
            // The pointer and both references share one object.
            assert_eq!(Arc::strong_count(o), 3);
        }
        (Some(_), None) => panic!("pointer lost"),
    }
}

#[test]
fn an_object_survives_a_text_round_trip() {
    let test = create_test_object();
    let data = write_object(&test, StreamType::Text).unwrap();
    assert!(data.starts_with(b"TOS 1.00"));
    let out: TestSerializable = read_object(&data).unwrap();
    compare_objects(&test, &out);
}

#[test]
fn an_object_survives_a_binary_round_trip() {
    let test = create_test_object();
    let data = write_object(&test, StreamType::Binary).unwrap();
    assert!(data.starts_with(b"BOS 1.00"));
    let out: TestSerializable = read_object(&data).unwrap();
    compare_objects(&test, &out);
}

/// A file of the reference engine's under `tests/assets/jolt`.
pub(crate) fn jolt_asset(path: &str) -> Vec<u8> {
    let full = format!("{}/tests/assets/jolt/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

#[test]
fn the_human_ragdoll_asset_loads() {
    use crate::constraints::AnyConstraintSettings;
    use crate::math::to_vec3a;
    use crate::ragdoll::RagdollSettings;
    use crate::shape::{DecoratedShape, RotatedTranslatedShape, ShapeSubType};

    let ragdoll: RagdollSettings = read_object(&jolt_asset("Human.tof")).unwrap();
    let skeleton = &ragdoll.skeleton;
    assert_eq!(skeleton.joint_count(), 23);
    assert_eq!(skeleton.joint(0).name, "hipsBone");
    assert_eq!(skeleton.joint(0).parent_joint_index, None);
    assert_eq!(skeleton.joint(1).name, "R_Leg_sjnt_0");
    assert_eq!(skeleton.joint(1).parent_joint_index, Some(0));
    assert!(skeleton.are_joints_correctly_ordered());

    assert_eq!(ragdoll.parts.len(), 23);
    let root = &ragdoll.parts[0].body;
    assert_eq!(
        to_vec3a(root.position),
        Vec3A::new(0.0, 0.931122005, -0.0230349991)
    );
    assert_eq!(root.rotation, Quat::from_xyzw(0.0, 1.0, 0.0, 0.0));
    assert_eq!(root.object_layer, 4);
    assert_eq!(root.motion_type, crate::body::MotionType::Dynamic);
    assert_eq!(root.linear_damping, 0.0500000007);
    assert_eq!(root.max_angular_velocity, 47.1238899);
    // A one child static compound becomes a rotated translated capsule (the file's 32 bit user
    // data is skipped).
    assert_eq!(root.shape.sub_type(), ShapeSubType::RotatedTranslated);
    let rt = (root.shape.as_ref() as &dyn std::any::Any)
        .downcast_ref::<RotatedTranslatedShape>()
        .unwrap();
    assert_eq!(rt.inner_shape().sub_type(), ShapeSubType::Capsule);
    assert_eq!(
        rt.position(),
        Vec3A::new(9.89999971e-05, -0.0391060002, 1.80000006e-05)
    );
    assert!(ragdoll.parts[0].to_parent.is_none());

    // Every part has its joint index as sub group in one shared group filter.
    let filter = root.collision_group.group_filter.clone().unwrap();
    for (i, p) in ragdoll.parts.iter().enumerate() {
        assert_eq!(p.body.collision_group.sub_group_id, i as u32);
        let f = p.body.collision_group.group_filter.as_ref().unwrap();
        assert!(Arc::ptr_eq(f, &filter));
    }

    let Some(AnyConstraintSettings::SwingTwist(st)) = &ragdoll.parts[1].to_parent else {
        panic!("swing twist expected");
    };
    assert_eq!(st.common.draw_constraint_size, 0.100000001);
    assert_eq!(
        to_vec3a(st.position1),
        Vec3A::new(0.104854003, 0.930898011, -0.0231149998)
    );
    assert_eq!(st.normal_half_cone_angle, 0.785398006);
    assert_eq!(st.twist_max_angle, 0.578072011);
    assert_eq!(st.max_friction_torque, 5.0);
    let m = st.swing_motor_settings;
    assert_eq!(m.spring_settings.frequency_or_stiffness, 20.0);
    assert_eq!(m.spring_settings.damping, 2.0);
    assert_eq!(
        (m.min_force_limit, m.max_force_limit),
        (-f32::MAX, f32::MAX)
    );
    assert_eq!((m.min_torque_limit, m.max_torque_limit), (-1000.0, 1000.0));
    assert_eq!(ragdoll.body_index_to_constraint_index()[1], Some(0));
}

#[test]
fn built_hulls_and_compounds_write_as_settings_that_rebuild_them() {
    use crate::body::{BodyCreationSettings, MotionType};
    use crate::shape::{
        BoxShape, CompoundShapeSettings, ConvexHullShapeSettings, ShapeSettings, SphereShape,
        StaticCompoundShapeSettings,
    };

    let mut points: Vec<Vec3A> = (0..8)
        .map(|i| {
            Vec3A::new(
                (i & 1) as f32,
                (i >> 1 & 1) as f32 * 2.0,
                (i >> 2) as f32 * 0.5,
            )
        })
        .collect();
    points.extend([Vec3A::new(0.5, 3.0, 0.25), Vec3A::new(0.5, 1.0, 0.25)]);
    let hull = ConvexHullShapeSettings::new(points).create().unwrap();
    // Children of unequal mass, so the center of mass is not a round number.
    let mut compound = CompoundShapeSettings::default();
    compound.add_shape(Vec3A::X, Quat::IDENTITY, Arc::new(SphereShape::new(0.5)), 0);
    let rotation = Quat::from_rotation_z(0.5);
    let small_box = Arc::new(BoxShape::new(Vec3A::new(0.5, 0.25, 0.125), 0.05));
    compound.add_shape(Vec3A::new(-1.0, 0.25, 0.0), rotation, small_box, 9);
    let compound = StaticCompoundShapeSettings(compound).create().unwrap();

    for shape in [hull, compound] {
        let body = BodyCreationSettings::new(
            shape.clone(),
            Default::default(),
            Quat::IDENTITY,
            MotionType::Dynamic,
            0,
        );
        for stream_type in [StreamType::Text, StreamType::Binary] {
            let data = write_object(&body, stream_type).unwrap();
            let back: BodyCreationSettings = read_object(&data).unwrap();
            let (a, b) = (&back.shape, &shape);
            assert_eq!(a.sub_type(), b.sub_type());
            assert!(a.center_of_mass().abs_diff_eq(b.center_of_mass(), 1.0e-6));
            assert!((a.volume() - b.volume()).abs() < 1.0e-5 * b.volume());
            let (ab, bb) = (a.local_bounds(), b.local_bounds());
            assert!(ab.min.abs_diff_eq(bb.min, 1.0e-6) && ab.max.abs_diff_eq(bb.max, 1.0e-6));
            let (am, bm) = (a.mass_properties(), b.mass_properties());
            assert!((am.mass - bm.mass).abs() < 1.0e-4 * bm.mass);
            assert!(am.inertia.abs_diff_eq(bm.inertia, 1.0e-4 * bm.mass));
        }
    }
}

#[test]
fn bodies_write_the_shape_settings_they_were_made_from() {
    use crate::body::{BodyCreationSettings, MotionType};
    use crate::geometry::IndexedTriangle;
    use crate::shape::{
        ConvexHullShapeSettings, HeightFieldShapeSettings, MeshShapeSettings, ShapeSettings,
    };

    // Input points in an order the built hull does not keep, and a tolerance it does not keep.
    let points = vec![
        Vec3A::new(0.5, 3.0, 0.25),
        Vec3A::new(1.0, 0.0, 0.0),
        Vec3A::new(0.0, 0.0, 0.0),
        Vec3A::new(0.5, 1.0, 0.25),
        Vec3A::new(0.0, 0.0, 1.0),
        Vec3A::new(1.0, 0.0, 1.0),
    ];
    let hull = ConvexHullShapeSettings {
        hull_tolerance: 0.01,
        ..ConvexHullShapeSettings::new(points)
    };
    let mesh = MeshShapeSettings::new(
        vec![Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::new(1.0, 0.0, 1.0)],
        vec![IndexedTriangle::new(0, 2, 1), IndexedTriangle::new(1, 2, 3)],
        Vec::new(),
    );
    let samples: Vec<f32> = (0..16).map(|i| (i as f32 * 0.7).sin()).collect();
    let height_field = HeightFieldShapeSettings::new(&samples, Vec3A::ZERO, Vec3A::ONE, 4);
    let all: [Arc<dyn ShapeSettings>; 3] = [Arc::new(hull), Arc::new(mesh), Arc::new(height_field)];
    for settings in all {
        let mut body = BodyCreationSettings::new(
            settings.create().unwrap(),
            Default::default(),
            Quat::IDENTITY,
            MotionType::Static,
            0,
        );
        body.shape_settings = Some(settings.clone());
        for stream_type in [StreamType::Text, StreamType::Binary] {
            let data = write_object(&body, stream_type).unwrap();
            let back: BodyCreationSettings = read_object(&data).unwrap();
            let kept = back.shape_settings.as_ref().expect("settings kept");
            assert_eq!(format!("{kept:?}"), format!("{settings:?}"));
            assert_eq!(back.shape.sub_type(), body.shape.sub_type());
            assert_eq!(write_object(&back, stream_type).unwrap(), data);
        }
    }
}

#[test]
fn built_meshes_and_height_fields_without_settings_are_written_as_no_shape() {
    use crate::body::{BodyCreationSettings, MotionType};
    use crate::geometry::IndexedTriangle;
    use crate::shape::{
        CompoundShapeSettings, HeightFieldShapeSettings, MeshShapeSettings, ShapeSettings,
        SphereShape, StaticCompoundShapeSettings,
    };

    let mesh = MeshShapeSettings::new(
        vec![Vec3::ZERO, Vec3::X, Vec3::Z],
        vec![IndexedTriangle::new(0, 2, 1)],
        Vec::new(),
    )
    .create()
    .unwrap();
    let height_field = HeightFieldShapeSettings::new(&[0.0; 16], Vec3A::ZERO, Vec3A::ONE, 4)
        .create()
        .unwrap();
    let mut compound = CompoundShapeSettings::default();
    compound.add_shape(
        Vec3A::ZERO,
        Quat::IDENTITY,
        Arc::new(SphereShape::new(0.5)),
        0,
    );
    compound.add_shape(Vec3A::X, Quat::IDENTITY, mesh.clone(), 0);
    let compound = StaticCompoundShapeSettings(compound).create().unwrap();
    for shape in [mesh, height_field, compound] {
        let body = BodyCreationSettings::new(
            shape,
            Default::default(),
            Quat::IDENTITY,
            MotionType::Static,
            0,
        );
        for stream_type in [StreamType::Text, StreamType::Binary] {
            let data = write_object(&body, stream_type).unwrap();
            let text = String::from_utf8_lossy(&data);
            assert!(!text.contains("MeshShapeSettings") && !text.contains("HeightFieldShape"));
            let e = read_object::<BodyCreationSettings>(&data).unwrap_err();
            assert!(e.0.contains("Missing shape settings"), "{e}");
        }
    }
}

#[test]
fn a_body_made_from_a_built_mesh_writes_like_the_reference_engine() {
    use crate::body::{BodyCreationSettings, MotionType};
    use crate::shape::{MeshShapeSettings, ShapeSettings};

    let triangle = crate::geometry::Triangle::new(Vec3::ZERO, Vec3::Z, Vec3::X);
    let mesh = MeshShapeSettings::from_triangles(&[triangle], Vec::new());
    let body = BodyCreationSettings::new(
        mesh.create().unwrap(),
        Default::default(),
        Quat::IDENTITY,
        MotionType::Dynamic,
        0,
    );
    for (ext, stream_type) in [("tof", StreamType::Text), ("bof", StreamType::Binary)] {
        let name = format!("built_shape_body{OWN_PRECISION}.{ext}");
        let expected = jolt_asset(&format!("reference/{name}"));
        assert_same_stream(&write_object(&body, stream_type).unwrap(), &expected, &name);
    }
}

/// The large terrain scenes of the reference engine's samples are not copied; this reads them
/// from the asset directory in `LUNA_JOLT_ASSETS`.
#[test]
#[ignore = "needs the reference engine's sample assets"]
fn the_terrain_scenes_load() {
    let dir = std::env::var("LUNA_JOLT_ASSETS").expect("LUNA_JOLT_ASSETS");
    for name in ["terrain1.bof", "terrain2.bof"] {
        let data = std::fs::read(format!("{dir}/{name}")).unwrap();
        let scene: crate::scene::PhysicsScene = read_object(&data).unwrap();
        assert!(!scene.bodies.is_empty(), "{name}");
        let (bp, obj_vs_bp, pairs) = crate::layers::tests::test_layer_setup();
        let mut world =
            crate::world::PhysicsWorld::new(scene.bodies.len() as u32, bp, obj_vs_bp, pairs);
        assert!(scene.create_bodies(&mut world), "{name}");
    }
}

#[test]
fn the_human_animation_and_skeleton_assets_load() {
    use crate::skeleton::{SkeletalAnimation, Skeleton};

    let walk: SkeletalAnimation = read_object(&jolt_asset("Human/walk.tof")).unwrap();
    assert_eq!(walk.animated_joints.len(), 23);
    let hips = &walk.animated_joints[0];
    assert_eq!(hips.joint_name, "hipsBone");
    assert_eq!(hips.keyframes.len(), 85);
    let k = &hips.keyframes[1];
    assert_eq!(k.time, 0.033333);
    assert_eq!(
        k.state.rotation,
        Quat::from_xyzw(0.023715, 0.998435, -0.035948, 0.035676)
    );
    assert_eq!(
        k.state.translation,
        Vec3A::new(-0.017689, 0.881168, 0.001381)
    );
    // Files without the looping attribute keep the default.
    assert!(walk.is_looping);

    for name in [
        "dead_pose1",
        "dead_pose2",
        "dead_pose3",
        "dead_pose4",
        "neutral",
        "neutral_hd",
        "jog_hd",
    ] {
        let a: SkeletalAnimation = read_object(&jolt_asset(&format!("Human/{name}.tof"))).unwrap();
        assert!(!a.animated_joints.is_empty(), "{name}");
    }

    let skeleton: Skeleton = read_object(&jolt_asset("Human/skeleton_hd.tof")).unwrap();
    assert_eq!(skeleton.joint_count(), 71);
    assert_eq!(skeleton.joint(0).name, "rootBone");
    assert_eq!(skeleton.joint(0).parent_joint_index, None);
    assert_eq!(skeleton.joint(1).name, "hipsBone");
    assert_eq!(skeleton.joint(1).parent_joint_index, Some(0));
}

#[test]
fn damaged_streams_fail_without_panicking() {
    use crate::ragdoll::RagdollSettings;
    let human = jolt_asset("Human.tof");
    let binary = write_object(
        &read_object::<RagdollSettings>(&human).unwrap(),
        StreamType::Binary,
    )
    .unwrap();
    for data in [&human, &binary] {
        for len in (0..data.len()).step_by(97) {
            assert!(
                read_object::<RagdollSettings>(&data[..len]).is_err(),
                "{len}"
            );
        }
    }
    let mut flipped = binary.clone();
    for i in (12..flipped.len()).step_by(31) {
        flipped[i] ^= 0xa5;
        let _ = read_object::<RagdollSettings>(&flipped);
        flipped[i] ^= 0xa5;
    }
    assert!(read_object::<RagdollSettings>(b"XOS 1.00 ").is_err());
    assert!(read_object::<RagdollSettings>(b"TOS 2.00 ").is_err());
}

#[test]
fn streams_with_infinities_or_nans_are_rejected() {
    use crate::shape::{BoxShapeSettings, ShapeSettings};
    let settings: Arc<dyn ShapeSettings> = Arc::new(BoxShapeSettings::new(Vec3A::splat(0.5)));
    let text = String::from_utf8(write_object(&settings, StreamType::Text).unwrap()).unwrap();
    assert!(read_object::<Arc<dyn ShapeSettings>>(text.as_bytes()).is_ok());
    for bad in ["nan", "inf", "1e39"] {
        let damaged = text.replacen("0.5", bad, 1);
        assert!(
            read_object::<Arc<dyn ShapeSettings>>(damaged.as_bytes()).is_err(),
            "{bad}"
        );
    }
    let mut binary = write_object(&settings, StreamType::Binary).unwrap();
    let half = 0.5f32.to_le_bytes();
    let at = binary.windows(4).position(|w| w == half).unwrap();
    binary[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(read_object::<Arc<dyn ShapeSettings>>(&binary).is_err());
}

/// Writes luna's own streams into the directory in `LUNA_OBJECT_STREAM_DUMP`, for the reference
/// engine to read back.
#[test]
#[ignore = "writes files for the reference engine"]
fn objects_written_for_the_reference_engine() {
    use crate::ragdoll::RagdollSettings;
    let dir = std::env::var("LUNA_OBJECT_STREAM_DUMP").expect("LUNA_OBJECT_STREAM_DUMP");
    let human: RagdollSettings = read_object(&jolt_asset("Human.tof")).unwrap();
    let test = create_test_object();
    for (ext, stream_type) in [("tof", StreamType::Text), ("bof", StreamType::Binary)] {
        let path = |name: &str| format!("{dir}/{name}{OWN_PRECISION}.{ext}");
        std::fs::write(path("human"), write_object(&human, stream_type).unwrap()).unwrap();
        let bytes = write_object(&test, stream_type).unwrap();
        std::fs::write(path("test_serializable"), bytes).unwrap();
    }
}

/// The suffix of the reference files written with the precision of this build, where the
/// precisions differ.
#[cfg(not(feature = "double-precision"))]
const OWN_PRECISION: &str = "";
#[cfg(feature = "double-precision")]
const OWN_PRECISION: &str = ".double";

fn reference_exists(file: &str) -> bool {
    std::path::Path::new(&format!(
        "{}/tests/assets/jolt/reference/{file}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .exists()
}

/// Fails with the first line (text) or byte (binary) where two streams differ.
fn assert_same_stream(actual: &[u8], expected: &[u8], label: &str) {
    if actual == expected {
        return;
    }
    if expected.starts_with(b"TOS") {
        let (a, e) = (
            String::from_utf8_lossy(actual),
            String::from_utf8_lossy(expected),
        );
        let (al, el): (Vec<_>, Vec<_>) = (a.lines().collect(), e.lines().collect());
        let diffs: Vec<String> = (0..al.len().max(el.len()))
            .filter(|&i| al.get(i) != el.get(i))
            .take(8)
            .map(|i| {
                format!(
                    "line {}: written {:?}, reference {:?}",
                    i + 1,
                    al.get(i),
                    el.get(i)
                )
            })
            .collect();
        panic!("{label} differs:\n{}", diffs.join("\n"));
    }
    let i = actual.iter().zip(expected).position(|(x, y)| x != y);
    panic!(
        "{label}: byte {:?} differs (written {} bytes, reference {})",
        i,
        actual.len(),
        expected.len()
    );
}

/// Reads the reference engine's file `name` in both formats and precisions, and checks that
/// writing what was read gives back the reference engine's bytes for this build's precision
/// (a single precision build turns double precision files into its own).
fn check_reference<T: super::OsObject>(name: &str) -> T {
    let has_double = reference_exists(&format!("{name}.double.tof"));
    let own = if has_double {
        format!("{name}{OWN_PRECISION}")
    } else {
        name.to_string()
    };
    let mut result = None;
    for (ext, stream_type) in [("tof", StreamType::Text), ("bof", StreamType::Binary)] {
        let expected = jolt_asset(&format!("reference/{own}.{ext}"));
        let v: T = read_object(&expected).unwrap();
        let label = format!("{own}.{ext}");
        assert_same_stream(&write_object(&v, stream_type).unwrap(), &expected, &label);
        if has_double {
            let other = if OWN_PRECISION.is_empty() {
                format!("{name}.double.{ext}")
            } else {
                format!("{name}.{ext}")
            };
            let o: T = read_object(&jolt_asset(&format!("reference/{other}"))).unwrap();
            if OWN_PRECISION.is_empty() {
                assert_same_stream(&write_object(&o, stream_type).unwrap(), &expected, &other);
            }
        }
        result.get_or_insert(v);
    }
    result.unwrap()
}

#[test]
fn the_test_object_written_by_the_reference_engine_reads_and_writes_back_identically() {
    let out: TestSerializable = check_reference("test_serializable");
    let mut expected = create_test_object();
    // The reference engine's sine and cosine differ in the last bits.
    let approx = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    let (o, e) = (&out.base, &mut expected.base);
    assert!(approx(&o.quat.to_array(), &e.quat.to_array()));
    assert!(approx(&o.mat44.to_cols_array(), &e.mat44.to_cols_array()));
    assert!(approx(
        &o.dmat44.columns.map(|c| c.to_array()).concat(),
        &e.dmat44.columns.map(|c| c.to_array()).concat()
    ));
    (e.quat, e.mat44, e.dmat44) = (o.quat, o.mat44, o.dmat44);
    compare_objects(&expected, &out);
}

#[test]
fn every_kind_of_shape_settings_written_by_the_reference_engine_reads_and_writes_back() {
    let root: Arc<dyn crate::shape::ShapeSettings> = check_reference("shapes");
    let root = (root.as_ref() as &dyn std::any::Any)
        .downcast_ref::<crate::shape::StaticCompoundShapeSettings>()
        .unwrap();
    assert_eq!(root.user_data, 42);
    assert_eq!(root.sub_shapes.len(), 17);
    let ShapeSource::Settings(first) = &root.sub_shapes[0].shape else {
        panic!("settings expected");
    };
    let ShapeSource::Settings(last) = &root.sub_shapes[16].shape else {
        panic!("settings expected");
    };
    // The sphere is listed twice and stays one object.
    assert!(Arc::ptr_eq(first, last));
    let sphere = (first.as_ref() as &dyn std::any::Any)
        .downcast_ref::<crate::shape::SphereShapeSettings>()
        .unwrap();
    assert_eq!(sphere.radius, 0.5);
    assert_eq!(sphere.density, 1234.5);
    assert_eq!(sphere.user_data, 0x123456789abcdef);
    assert_eq!(sphere.material.as_ref().unwrap().debug_name(), "Mat1");
    assert_eq!(
        sphere.material.as_ref().unwrap().debug_color(),
        [10, 20, 30, 40]
    );
    assert_eq!(root.sub_shapes[3].user_data, 103);
    assert_eq!(root.sub_shapes[3].position, Vec3A::new(3.0, 1.5, -0.75));
    let ShapeSource::Settings(mesh) = &root.sub_shapes[10].shape else {
        panic!("settings expected");
    };
    let mesh = (mesh.as_ref() as &dyn std::any::Any)
        .downcast_ref::<crate::shape::MeshShapeSettings>()
        .unwrap();
    assert_eq!(mesh.indexed_triangles[1].idx, [0, 2, 3]);
    assert_eq!(mesh.indexed_triangles[1].user_data, 8);
    assert_eq!(mesh.materials[1].debug_name(), "Mat \"two\"\n\tescaped \\");
    assert_eq!(
        mesh.build_quality,
        crate::shape::BuildQuality::FavorBuildSpeed
    );
    // Every child creates a shape.
    for s in &root.sub_shapes {
        s.shape.create().unwrap();
    }
}

#[test]
fn constraint_and_soft_body_settings_written_by_the_reference_engine_read_and_write_back() {
    use crate::constraints::{AnyConstraintSettings, PathRotationConstraintType, SpringMode};
    let scene: crate::scene::PhysicsScene = check_reference("settings_scene");
    assert!(scene.bodies.is_empty());
    assert_eq!(scene.constraints.len(), 12);
    let c = &scene.constraints[5];
    assert_eq!((c.body1, c.body2), (2, crate::scene::FIXED_TO_WORLD));
    let AnyConstraintSettings::Point(p) = &scene.constraints[0].settings else {
        panic!("point expected");
    };
    assert_eq!(p.common.constraint_priority, 7);
    assert_eq!(p.common.user_data, 99);
    assert_eq!(p.space, crate::constraints::ConstraintSpace::LocalToBodyCom);
    assert_eq!(p.point1.to_array(), [1.25 as crate::math::Real, 2.5, 3.75]);
    let AnyConstraintSettings::Distance(d) = &scene.constraints[1].settings else {
        panic!("distance expected");
    };
    assert_eq!(
        d.limits_spring_settings.mode,
        SpringMode::StiffnessAndDamping
    );
    assert_eq!(d.limits_spring_settings.frequency_or_stiffness, 100.0);
    let AnyConstraintSettings::SixDof(s) = &scene.constraints[7].settings else {
        panic!("six dof expected");
    };
    assert_eq!(s.max_friction, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    assert_eq!(s.limits_spring_settings[2].frequency_or_stiffness, 3.0);
    assert_eq!(s.motor_settings[5].max_torque_limit, 315.0);
    let AnyConstraintSettings::Path(path) = &scene.constraints[8].settings else {
        panic!("path expected");
    };
    assert_eq!(
        path.rotation_constraint_type,
        PathRotationConstraintType::ConstrainAroundNormal
    );
    assert_eq!(path.path.as_ref().unwrap().path_max_fraction(), 2.0);

    assert_eq!(scene.soft_bodies.len(), 2);
    let (a, b) = (&scene.soft_bodies[0], &scene.soft_bodies[1]);
    assert!(Arc::ptr_eq(&a.settings, &b.settings));
    let shared = &a.settings;
    assert_eq!(shared.vertices[2].inv_mass, 0.5);
    assert_eq!(shared.faces[1].vertex, [0, 2, 3]);
    assert_eq!(shared.skinned_constraints[0].weights[3].weight, 1.0);
    assert_eq!(shared.lra_constraints[0].max_distance, 1.25);
    assert_eq!(
        shared.materials[1].debug_name(),
        "Mat \"two\"\n\tescaped \\"
    );
    assert_eq!(b.object_layer, 2);
    assert_eq!(b.collision_group.sub_group_id, 1);
    assert!(b.faces_double_sided);
    let filter = a.collision_group.group_filter.as_ref().unwrap();
    assert!(!filter.can_collide(
        &crate::layers::CollisionGroup::new(Some(filter.clone()), 5, 0),
        &crate::layers::CollisionGroup::new(Some(filter.clone()), 5, 2)
    ));
}

#[test]
fn bodies_written_by_the_reference_engine_read_and_write_back() {
    use crate::body::{AllowedDofs, MotionQuality, MotionType, OverrideMassProperties};
    let scene: crate::scene::PhysicsScene = check_reference("bodies_scene");
    assert_eq!(scene.bodies.len(), 15);
    let b = &scene.bodies[1];
    assert_eq!(b.motion_type, MotionType::Kinematic);
    assert_eq!(b.allowed_dofs, AllowedDofs::PLANE_2D);
    assert!(b.allow_dynamic_or_kinematic);
    assert_eq!(b.motion_quality, MotionQuality::Discrete);
    assert_eq!(b.user_data, 1001);
    assert_eq!(b.position.z, (1234.56789 + 1.0) as crate::math::Real);
    let b = &scene.bodies[0];
    assert_eq!(
        b.override_mass_properties,
        OverrideMassProperties::MassAndInertiaProvided
    );
    assert_eq!(b.mass_properties_override.mass, 5.0);
    assert_eq!(
        b.mass_properties_override.inertia,
        crate::math::Mat3A::from_diagonal(glam::Vec3::new(1.0, 2.0, 3.0))
    );
    assert!(scene.bodies[3].collide_kinematic_vs_non_dynamic);
    assert_eq!(scene.constraints.len(), 1);
    // A world takes every body.
    let (bp, obj_vs_bp, pairs) = crate::layers::tests::test_layer_setup();
    let mut world = crate::world::PhysicsWorld::new(64, bp, obj_vs_bp, pairs);
    assert!(scene.create_bodies(&mut world));
}

#[test]
fn a_ragdoll_written_by_the_reference_engine_reads_and_writes_back() {
    let ragdoll: crate::ragdoll::RagdollSettings = check_reference("ragdoll");
    assert_eq!(ragdoll.skeleton.joint(2).name, "Hand");
    assert_eq!(ragdoll.skeleton.joint(2).parent_joint_index, Some(1));
    assert_eq!(ragdoll.parts.len(), 3);
    assert_eq!(ragdoll.additional_constraints[0].body_idx, [0, 2]);
    assert_eq!(
        ragdoll.constraint_index_to_body_idx_pair(),
        [(0, 1), (1, 2), (0, 2)]
    );
}

#[test]
fn vehicles_written_by_the_reference_engine_read_and_write_back() {
    use crate::vehicle::{
        MotorcycleControllerSettings, TrackedVehicleControllerSettings, TransmissionMode,
        VehicleConstraintSettings, WheelSettingsKind, WheeledVehicleControllerSettings,
    };
    let controller = |v: &VehicleConstraintSettings| -> Arc<dyn std::any::Any + Send + Sync> {
        v.controller.clone()
    };
    let wheeled: VehicleConstraintSettings = check_reference("wheeled_vehicle");
    assert_eq!(wheeled.max_pitch_roll_angle, 1.25);
    assert_eq!(wheeled.anti_roll_bars[0].stiffness, 500.0);
    assert!(matches!(wheeled.wheels[2], WheelSettingsKind::Wheeled(_)));
    let WheelSettingsKind::Wheeled(w) = &wheeled.wheels[1] else {
        panic!("wheeled wheel expected");
    };
    assert_eq!(w.lateral_friction.points[1].y, 1.0);
    assert!(w.base.enable_suspension_force_point);
    let c = controller(&wheeled);
    let c = c
        .downcast_ref::<WheeledVehicleControllerSettings>()
        .unwrap();
    assert_eq!(c.transmission.mode, TransmissionMode::Manual);
    assert_eq!(c.transmission.gear_ratios, [3.0, 2.0, 1.5, 1.0]);
    assert_eq!(c.engine.normalized_torque.points.len(), 3);
    assert_eq!(c.engine.inertia, 0.6);
    assert_eq!(c.differentials[0].right_wheel, Some(1));

    let motorcycle: VehicleConstraintSettings = check_reference("motorcycle");
    let c = controller(&motorcycle);
    let c = c.downcast_ref::<MotorcycleControllerSettings>().unwrap();
    assert_eq!(c.lean_smoothing_factor, 0.75);
    assert_eq!(c.wheeled.differentials[0].right_wheel, None);

    let tracked: VehicleConstraintSettings = check_reference("tracked_vehicle");
    assert!(matches!(tracked.wheels[3], WheelSettingsKind::Tracked(_)));
    let c = controller(&tracked);
    let c = c
        .downcast_ref::<TrackedVehicleControllerSettings>()
        .unwrap();
    assert_eq!(c.tracks[1].wheels, [1, 3]);
    assert_eq!(c.tracks[1].driven_wheel, 1);
}

#[test]
fn an_animation_written_by_the_reference_engine_reads_and_writes_back() {
    let animation: crate::skeleton::SkeletalAnimation = check_reference("animation");
    assert!(!animation.is_looping);
    assert_eq!(animation.animated_joints[1].joint_name, "Arm");
    let key = &animation.animated_joints[1].keyframes[2];
    assert_eq!(key.time, 1.0);
    assert_eq!(key.state.translation, Vec3A::new(0.2, 1.0, 0.0));
}
