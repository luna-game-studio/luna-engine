//! Shape settings, and built shapes turned back into settings.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use glam::{Quat, Vec3A, Vec4};

use super::{
    ClassDecl, Codec, Fields, Kind, Object, ObjectStreamError, OsClass, OsField, OsObject, OsRef,
    ReadContext, Result, TypeDecl, Value, WriteContext, abstract_decl, os_class, os_enum,
};
use crate::body::BodyCreationSettings;
use crate::geometry::{IndexedTriangle, Plane};
use crate::material::{MaterialRef, default_material};
use crate::shape::{
    BoxShape, BoxShapeSettings, BuildQuality, CapsuleShape, CapsuleShapeSettings, CompoundShape,
    CompoundShapeSettings, ConvexHullShape, ConvexHullShapeSettings, ConvexShape, CylinderShape,
    CylinderShapeSettings, DecoratedShape, EmptyShape, EmptyShapeSettings,
    HeightFieldShapeSettings, MeshShapeSettings, MutableCompoundShape,
    MutableCompoundShapeSettings, OffsetCenterOfMassShape, OffsetCenterOfMassShapeSettings,
    PlaneShape, PlaneShapeSettings, RotatedTranslatedShape, RotatedTranslatedShapeSettings,
    ScaledShape, ScaledShapeSettings, Shape, ShapeRef, ShapeSettings, ShapeSource, ShapeSubType,
    SphereShape, SphereShapeSettings, StaticCompoundShape, StaticCompoundShapeSettings, SubShapeId,
    SubShapeSettings, TaperedCapsuleShape, TaperedCapsuleShapeSettings, TaperedCylinderShape,
    TaperedCylinderShapeSettings, TriangleShape, TriangleShapeSettings,
};

pub(super) fn class_decls(out: &mut Vec<ClassDecl>) {
    out.push(abstract_decl(
        "ShapeSettings",
        vec![("mUserData", u64::decl())],
    ));
    out.extend([
        SphereShapeSettings::declaration(),
        BoxShapeSettings::declaration(),
        CapsuleShapeSettings::declaration(),
        TaperedCapsuleShapeSettings::declaration(),
        CylinderShapeSettings::declaration(),
        TaperedCylinderShapeSettings::declaration(),
        TriangleShapeSettings::declaration(),
        ConvexHullShapeSettings::declaration(),
        PlaneShapeSettings::declaration(),
        EmptyShapeSettings::declaration(),
        MeshShapeSettings::declaration(),
        HeightFieldShapeSettings::declaration(),
        RotatedTranslatedShapeSettings::declaration(),
        ScaledShapeSettings::declaration(),
        OffsetCenterOfMassShapeSettings::declaration(),
        CompoundShapeSettings::declaration(),
        SubShapeSettings::declaration(),
        StaticCompoundShapeSettings::declaration(),
        MutableCompoundShapeSettings::declaration(),
        Plane::declaration(),
        IndexedTriangle::declaration(),
    ]);
}

os_class!(SphereShapeSettings = "SphereShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mRadius": radius,
} new = SphereShapeSettings::new(0.0););

os_class!(BoxShapeSettings = "BoxShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mHalfExtent": half_extent,
    "mConvexRadius": convex_radius,
} new = BoxShapeSettings { convex_radius: 0.0, ..BoxShapeSettings::new(Vec3A::ZERO) };);

os_class!(CapsuleShapeSettings = "CapsuleShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mRadius": radius,
    "mHalfHeightOfCylinder": half_height_of_cylinder,
} new = CapsuleShapeSettings::new(0.0, 0.0););

os_class!(TaperedCapsuleShapeSettings = "TaperedCapsuleShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mHalfHeightOfTaperedCylinder": half_height_of_tapered_cylinder,
    "mTopRadius": top_radius,
    "mBottomRadius": bottom_radius,
} new = TaperedCapsuleShapeSettings::new(0.0, 0.0, 0.0););

os_class!(CylinderShapeSettings = "CylinderShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mHalfHeight": half_height,
    "mRadius": radius,
    "mConvexRadius": convex_radius,
} new = CylinderShapeSettings { convex_radius: 0.0, ..CylinderShapeSettings::new(0.0, 0.0) };);

os_class!(TaperedCylinderShapeSettings = "TaperedCylinderShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mHalfHeight": half_height,
    "mTopRadius": top_radius,
    "mBottomRadius": bottom_radius,
    "mConvexRadius": convex_radius,
} new = TaperedCylinderShapeSettings { convex_radius: 0.0, ..TaperedCylinderShapeSettings::new(0.0, 0.0, 0.0) };);

os_class!(TriangleShapeSettings = "TriangleShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mV1": v1,
    "mV2": v2,
    "mV3": v3,
    "mConvexRadius": convex_radius,
} new = TriangleShapeSettings::new(Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO););

os_class!(ConvexHullShapeSettings = "ConvexHullShapeSettings" {
    "mUserData": user_data,
    "mDensity": density,
    "mMaterial": material,
    "mPoints": points,
    "mMaxConvexRadius": max_convex_radius,
    "mMaxErrorConvexRadius": max_error_convex_radius,
    "mHullTolerance": hull_tolerance,
} new = ConvexHullShapeSettings::new(Vec::new()););

os_class!(PlaneShapeSettings = "PlaneShapeSettings" {
    "mUserData": user_data,
    "mPlane": plane,
    "mMaterial": material,
    "mHalfExtent": half_extent,
} new = PlaneShapeSettings::new(Plane::new(Vec3A::Y, 0.0)););

os_class!(EmptyShapeSettings = "EmptyShapeSettings" {
    "mUserData": user_data,
    "mCenterOfMass": center_of_mass,
});

os_enum!(BuildQuality {
    FavorRuntimePerformance = 0,
    FavorBuildSpeed = 1,
});

os_class!(MeshShapeSettings = "MeshShapeSettings" {
    "mUserData": user_data,
    "mTriangleVertices": triangle_vertices,
    "mIndexedTriangles": indexed_triangles,
    "mMaterials": materials,
    "mMaxTrianglesPerLeaf": max_triangles_per_leaf,
    "mActiveEdgeCosThresholdAngle": active_edge_cos_threshold_angle,
    "mPerTriangleUserData": per_triangle_user_data,
    "mBuildQuality": build_quality,
});

os_class!(HeightFieldShapeSettings = "HeightFieldShapeSettings" {
    "mUserData": user_data,
    "mHeightSamples": height_samples,
    "mOffset": offset,
    "mScale": scale,
    "mMinHeightValue": min_height_value,
    "mMaxHeightValue": max_height_value,
    "mMaterialsCapacity": materials_capacity,
    "mSampleCount": sample_count,
    "mBlockSize": block_size,
    "mBitsPerSample": bits_per_sample,
    "mMaterialIndices": material_indices,
    "mMaterials": materials,
    "mActiveEdgeCosThresholdAngle": active_edge_cos_threshold_angle,
});

/// What decorated shapes hold until their inner shape is read.
fn no_shape() -> ShapeSource {
    ShapeSource::Shape(Arc::new(EmptyShape::new(Vec3A::ZERO)))
}

os_class!(RotatedTranslatedShapeSettings = "RotatedTranslatedShapeSettings" {
    "mUserData": user_data,
    "mInnerShape": inner_shape,
    "mPosition": position,
    "mRotation": rotation,
} new = RotatedTranslatedShapeSettings::new(Vec3A::ZERO, Quat::IDENTITY, no_shape()););

os_class!(ScaledShapeSettings = "ScaledShapeSettings" {
    "mUserData": user_data,
    "mInnerShape": inner_shape,
    "mScale": scale,
} new = ScaledShapeSettings::new(no_shape(), Vec3A::ONE););

os_class!(OffsetCenterOfMassShapeSettings = "OffsetCenterOfMassShapeSettings" {
    "mUserData": user_data,
    "mInnerShape": inner_shape,
    "mOffset": offset,
} new = OffsetCenterOfMassShapeSettings::new(Vec3A::ZERO, no_shape()););

os_class!(SubShapeSettings = "CompoundShapeSettings::SubShapeSettings" {
    "mShape": shape,
    "mPosition": position,
    "mRotation": rotation,
    "mUserData": user_data,
} new = SubShapeSettings { shape: no_shape(), position: Vec3A::ZERO, rotation: Quat::IDENTITY, user_data: 0 };);

os_class!(CompoundShapeSettings = "CompoundShapeSettings" {
    "mUserData": user_data,
    "mSubShapes": sub_shapes,
});

os_class!(StaticCompoundShapeSettings = "StaticCompoundShapeSettings" [0] {});

os_class!(MutableCompoundShapeSettings = "MutableCompoundShapeSettings" [0] {});

impl OsClass for Plane {
    const NAME: &'static str = "Plane";
    fn attributes(out: &mut Vec<(&'static str, TypeDecl)>) {
        out.push(("mNormalAndConstant", Vec4::decl()));
    }
    fn write_attributes(&self, w: &mut WriteContext, out: &mut Fields) {
        out.push(
            "mNormalAndConstant",
            self.normal().extend(self.constant()).write(w),
        );
    }
    fn read_attributes(&mut self, fields: &Fields, r: &mut ReadContext) -> Result<()> {
        if let Some(v) = fields.get("mNormalAndConstant") {
            let v = Vec4::read(v, r)?;
            *self = Plane::new(v.truncate().into(), v.w);
        }
        Ok(())
    }
    fn new_for_read() -> Self {
        Plane::new(Vec3A::Y, 0.0)
    }
}

os_class!(IndexedTriangle = "IndexedTriangle" {
    "mIdx": idx,
    "mMaterialIndex": material_index,
    "mUserData": user_data,
});

/// Downcasts `settings` to the first of the listed types it is, and writes it.
macro_rules! settings_family {
    ($($t:ty),+ $(,)?) => {
        impl OsObject for Arc<dyn ShapeSettings> {
            fn to_object(&self, w: &mut WriteContext) -> Object {
                let any: &dyn Any = &**self;
                $(if let Some(s) = any.downcast_ref::<$t>() {
                    return s.to_object(w);
                })+
                if let Some(o) = super::SHAPE_SETTINGS.write(&**self, w) {
                    return o;
                }
                w.fail(format!("Shape settings {self:?} cannot be written"));
                Object { class: "ShapeSettings".into(), fields: Fields::default() }
            }

            fn from_object(o: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
                $(if o.class == <$t>::NAME {
                    return Ok(Some(Arc::new(<$t>::read_fields(&o.fields, r)?)));
                })+
                super::SHAPE_SETTINGS.read(o, r)
            }
        }
    };
}

settings_family!(
    SphereShapeSettings,
    BoxShapeSettings,
    CapsuleShapeSettings,
    TaperedCapsuleShapeSettings,
    CylinderShapeSettings,
    TaperedCylinderShapeSettings,
    TriangleShapeSettings,
    ConvexHullShapeSettings,
    PlaneShapeSettings,
    EmptyShapeSettings,
    MeshShapeSettings,
    HeightFieldShapeSettings,
    RotatedTranslatedShapeSettings,
    ScaledShapeSettings,
    OffsetCenterOfMassShapeSettings,
    StaticCompoundShapeSettings,
    MutableCompoundShapeSettings,
);

impl OsRef for Arc<dyn ShapeSettings> {
    const CLASS: &'static str = "ShapeSettings";
    fn key(&self) -> Option<usize> {
        Some(Arc::as_ptr(self) as *const () as usize)
    }
}

impl OsField for ShapeSource {
    fn decl() -> TypeDecl {
        TypeDecl {
            depth: 0,
            kind: Kind::Ref("ShapeSettings"),
        }
    }
    fn write(&self, w: &mut WriteContext) -> Value {
        match self {
            ShapeSource::Settings(s) => w.reference(s),
            ShapeSource::Shape(s) => shape_reference(s, w),
        }
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Self> {
        Option::<Arc<dyn ShapeSettings>>::read(v, r)?
            .map(ShapeSource::Settings)
            .ok_or_else(|| ObjectStreamError::new("Missing shape settings"))
    }
}

/// The shape of a body: the settings it was made from when it has them, otherwise its built
/// shape turned back into settings. Reading creates the shape and keeps the settings.
pub(super) struct BodyShape;

impl Codec<BodyCreationSettings> for BodyShape {
    fn decl() -> TypeDecl {
        ShapeSource::decl()
    }
    fn write(body: &BodyCreationSettings, w: &mut WriteContext) -> Value {
        match &body.shape_settings {
            Some(settings) => w.reference(settings),
            None => shape_reference(&body.shape, w),
        }
    }
    fn read(_v: &Value, _r: &mut ReadContext) -> Result<BodyCreationSettings> {
        Err(ObjectStreamError::new("A body shape is read into its body"))
    }
    fn read_into(body: &mut BodyCreationSettings, v: &Value, r: &mut ReadContext) -> Result<()> {
        let settings = Option::<Arc<dyn ShapeSettings>>::read(v, r)?
            .ok_or_else(|| ObjectStreamError::new("Missing shape settings"))?;
        body.shape = create_shared(&settings, &mut r.shapes)?;
        body.shape_settings = Some(settings);
        Ok(())
    }
}

/// Creates the shape of `settings`, and of each settings object inside it only once, so shapes
/// that share settings in the stream share the created shape too.
fn create_shared(
    settings: &Arc<dyn ShapeSettings>,
    created: &mut HashMap<usize, ShapeRef>,
) -> Result<ShapeRef> {
    let key = Arc::as_ptr(settings) as *const () as usize;
    if let Some(shape) = created.get(&key) {
        return Ok(shape.clone());
    }
    let mut child = |source: &ShapeSource| -> Result<ShapeSource> {
        Ok(match source {
            ShapeSource::Settings(s) => ShapeSource::Shape(create_shared(s, created)?),
            ShapeSource::Shape(s) => ShapeSource::Shape(s.clone()),
        })
    };
    let any: &dyn Any = &**settings;
    let shape = if let Some(s) = any.downcast_ref::<RotatedTranslatedShapeSettings>() {
        let inner_shape = child(&s.inner_shape)?;
        RotatedTranslatedShapeSettings {
            inner_shape,
            ..s.clone()
        }
        .create()
    } else if let Some(s) = any.downcast_ref::<ScaledShapeSettings>() {
        let inner_shape = child(&s.inner_shape)?;
        ScaledShapeSettings {
            inner_shape,
            ..s.clone()
        }
        .create()
    } else if let Some(s) = any.downcast_ref::<OffsetCenterOfMassShapeSettings>() {
        let inner_shape = child(&s.inner_shape)?;
        OffsetCenterOfMassShapeSettings {
            inner_shape,
            ..s.clone()
        }
        .create()
    } else if let Some(s) = any.downcast_ref::<StaticCompoundShapeSettings>() {
        let mut c = s.0.clone();
        for sub in &mut c.sub_shapes {
            sub.shape = child(&sub.shape)?;
        }
        StaticCompoundShapeSettings(c).create()
    } else if let Some(s) = any.downcast_ref::<MutableCompoundShapeSettings>() {
        let mut c = s.0.clone();
        for sub in &mut c.sub_shapes {
            sub.shape = child(&sub.shape)?;
        }
        MutableCompoundShapeSettings(c).create()
    } else {
        settings.create()
    }
    .map_err(|e| ObjectStreamError::new(format!("Shape cannot be created: {e}")))?;
    crate::shape::serialize::check_restored(&*shape).map_err(|e| ObjectStreamError::new(e.0))?;
    created.insert(key, shape.clone());
    Ok(shape)
}

/// A reference to the settings of a built shape. Shapes that cannot be turned back into settings
/// (mesh, height field, user shapes) are written as no shape, as the reference engine writes a
/// shape it holds only in built form.
fn shape_reference(shape: &ShapeRef, w: &mut WriteContext) -> Value {
    let key = Arc::as_ptr(shape) as *const () as usize;
    let Ok(settings) = settings_of(shape) else {
        return Value::Ref(0);
    };
    // The shape stays alive with its settings, so its address keys it while writing.
    w.reference_with(Some(key), (shape.clone(), settings), |(_, s), w| {
        s.to_object(w)
    })
}

/// The material a convex shape was given (`None` for the default one).
fn own_material(shape: &ShapeRef) -> Option<MaterialRef> {
    let m = shape.material(SubShapeId::EMPTY);
    (!Arc::ptr_eq(m, default_material())).then(|| m.clone())
}

/// Settings that create `shape` again (up to rounding of compound child positions).
pub(super) fn settings_of(shape: &ShapeRef) -> std::result::Result<Arc<dyn ShapeSettings>, String> {
    fn get<T: 'static>(shape: &ShapeRef) -> &T {
        (shape.as_ref() as &dyn Any)
            .downcast_ref()
            .expect("shape of its sub type")
    }
    let user_data = shape.user_data();
    let child = |s: &ShapeRef| ShapeSource::Shape(s.clone());
    let compound = |s: &dyn CompoundShape| {
        let com = s.center_of_mass();
        CompoundShapeSettings {
            sub_shapes: s
                .sub_shapes()
                .iter()
                .map(|c| SubShapeSettings {
                    shape: child(&c.shape),
                    position: c.position_com() - c.rotation() * c.shape.center_of_mass() + com,
                    rotation: c.rotation(),
                    user_data: c.user_data,
                })
                .collect(),
            user_data,
        }
    };
    Ok(match shape.sub_type() {
        ShapeSubType::Sphere => {
            let s = get::<SphereShape>(shape);
            Arc::new(SphereShapeSettings {
                radius: s.radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
            })
        }
        ShapeSubType::Box => {
            let s = get::<BoxShape>(shape);
            Arc::new(BoxShapeSettings {
                half_extent: s.half_extent(),
                convex_radius: s.convex_radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
            })
        }
        ShapeSubType::Capsule => {
            let s = get::<CapsuleShape>(shape);
            Arc::new(CapsuleShapeSettings {
                half_height_of_cylinder: s.half_height_of_cylinder(),
                radius: s.radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
            })
        }
        ShapeSubType::TaperedCapsule => {
            let s = get::<TaperedCapsuleShape>(shape);
            Arc::new(TaperedCapsuleShapeSettings {
                half_height_of_tapered_cylinder: s.half_height(),
                top_radius: s.top_radius(),
                bottom_radius: s.bottom_radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
            })
        }
        ShapeSubType::Cylinder => {
            let s = get::<CylinderShape>(shape);
            Arc::new(CylinderShapeSettings {
                half_height: s.half_height(),
                radius: s.radius(),
                convex_radius: s.convex_radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
            })
        }
        ShapeSubType::TaperedCylinder => {
            let s = get::<TaperedCylinderShape>(shape);
            Arc::new(TaperedCylinderShapeSettings {
                half_height: s.half_height(),
                top_radius: s.top_radius(),
                bottom_radius: s.bottom_radius(),
                convex_radius: s.convex_radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
            })
        }
        ShapeSubType::Triangle => {
            let s = get::<TriangleShape>(shape);
            let [v1, v2, v3] = s.vertices();
            Arc::new(TriangleShapeSettings {
                v1,
                v2,
                v3,
                convex_radius: s.convex_radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
            })
        }
        ShapeSubType::ConvexHull => {
            let s = get::<ConvexHullShape>(shape);
            let com = s.center_of_mass();
            Arc::new(ConvexHullShapeSettings {
                points: (0..s.num_points()).map(|i| s.point(i) + com).collect(),
                max_convex_radius: s.convex_radius(),
                material: own_material(shape),
                density: s.density(),
                user_data,
                ..ConvexHullShapeSettings::new(Vec::new())
            })
        }
        ShapeSubType::Plane => {
            let s = get::<PlaneShape>(shape);
            Arc::new(PlaneShapeSettings {
                plane: *s.plane(),
                material: own_material(shape),
                half_extent: s.half_extent(),
                user_data,
            })
        }
        ShapeSubType::Empty => Arc::new(EmptyShapeSettings {
            center_of_mass: shape.center_of_mass(),
            user_data,
        }),
        ShapeSubType::RotatedTranslated => {
            let s = get::<RotatedTranslatedShape>(shape);
            Arc::new(RotatedTranslatedShapeSettings {
                inner_shape: child(s.inner_shape()),
                position: s.position(),
                rotation: s.rotation(),
                user_data,
            })
        }
        ShapeSubType::Scaled => {
            let s = get::<ScaledShape>(shape);
            Arc::new(ScaledShapeSettings {
                inner_shape: child(s.inner_shape()),
                scale: s.scale(),
                user_data,
            })
        }
        ShapeSubType::OffsetCenterOfMass => {
            let s = get::<OffsetCenterOfMassShape>(shape);
            Arc::new(OffsetCenterOfMassShapeSettings {
                inner_shape: child(s.inner_shape()),
                offset: s.offset(),
                user_data,
            })
        }
        ShapeSubType::StaticCompound => {
            Arc::new(StaticCompoundShapeSettings(compound(get::<
                StaticCompoundShape,
            >(shape))))
        }
        ShapeSubType::MutableCompound => {
            Arc::new(MutableCompoundShapeSettings(compound(get::<
                MutableCompoundShape,
            >(shape))))
        }
        t => return Err(format!("A built {t:?} shape cannot be written as settings")),
    })
}

/// Jolt's material list entries may be null, which means the default material.
impl OsField for MaterialRef {
    fn decl() -> TypeDecl {
        Option::<MaterialRef>::decl()
    }
    fn write(&self, w: &mut WriteContext) -> Value {
        if Arc::ptr_eq(self, default_material()) {
            return Value::Ref(0);
        }
        w.reference(self)
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Self> {
        Ok(Option::<MaterialRef>::read(v, r)?.unwrap_or_else(|| default_material().clone()))
    }
}
