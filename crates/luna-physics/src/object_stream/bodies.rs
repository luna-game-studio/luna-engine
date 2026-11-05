//! Materials, group filters, collision groups, rigid and soft body settings and scenes.

use std::any::Any;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};

use super::fields::{Mat44From3, required_ref};
use super::shapes::BodyShape;
use super::{
    ClassDecl, Codec, Color, DataType, Fields, Object, ObjectStreamError, OsClass, OsField,
    OsObject, OsRef, ReadContext, Result, TypeDecl, Value, WriteContext, abstract_decl, os_class,
    os_enum,
};
use crate::body::{
    AllowedDofs, BodyCreationSettings, MotionQuality, MotionType, OverrideMassProperties,
};
use crate::constraints::AnyConstraintSettings;
use crate::layers::{CollisionGroup, GroupFilter, GroupFilterTable, ObjectLayer};
use crate::material::{MaterialRef, PhysicsMaterial, PhysicsMaterialSimple};
use crate::math::RVec3;
use crate::scene::{ConnectedConstraint, PhysicsScene};
use crate::shape::{EmptyShape, MassProperties};
use crate::soft_body::{
    DihedralBend, Edge, Face, InvBind, Lra, RodBendTwist, RodStretchShear, SkinWeight, Skinned,
    SoftBodyCreationSettings, SoftBodySharedSettings, Vertex, Volume,
};
use crate::stream::{StreamIn, StreamOut, StreamReader};

pub(super) fn class_decls(out: &mut Vec<ClassDecl>) {
    out.push(ClassDecl {
        is_abstract: false,
        ..abstract_decl("PhysicsMaterial", Vec::new())
    });
    out.push(abstract_decl("GroupFilter", Vec::new()));
    out.push(ClassDecl {
        is_abstract: false,
        ..abstract_decl(
            "Color",
            ["r", "g", "b", "a"]
                .map(|c| (c, TypeDecl::primitive(DataType::U8)))
                .into(),
        )
    });
    out.extend([
        PhysicsMaterialSimple::declaration(),
        GroupFilterTableAttributes::declaration(),
        CollisionGroup::declaration(),
        MassProperties::declaration(),
        BodyCreationSettings::declaration(),
        Vertex::declaration(),
        Face::declaration(),
        Edge::declaration(),
        RodStretchShear::declaration(),
        RodBendTwist::declaration(),
        DihedralBend::declaration(),
        Volume::declaration(),
        InvBind::declaration(),
        SkinWeight::declaration(),
        Skinned::declaration(),
        Lra::declaration(),
        SoftBodySharedSettings::declaration(),
        SoftBodyCreationSettings::declaration(),
        ConnectedConstraint::declaration(),
        PhysicsScene::declaration(),
    ]);
}

os_class!(PhysicsMaterialSimple = "PhysicsMaterialSimple" {
    "mDebugName": debug_name,
    "mDebugColor": debug_color as Color,
} new = PhysicsMaterialSimple::new("", [128, 128, 128, 255]););

/// Jolt's plain `PhysicsMaterial`, which has no attributes.
#[derive(Debug)]
struct PlainMaterial;

impl PhysicsMaterial for PlainMaterial {}

impl OsObject for MaterialRef {
    fn to_object(&self, w: &mut WriteContext) -> Object {
        if let Some(m) = (self.as_ref() as &dyn Any).downcast_ref::<PhysicsMaterialSimple>() {
            return m.to_object(w);
        }
        super::MATERIALS
            .write(&**self, w)
            .unwrap_or_else(|| Object {
                class: "PhysicsMaterial".into(),
                fields: Fields::default(),
            })
    }
    fn from_object(o: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
        Ok(match o.class.as_str() {
            "PhysicsMaterialSimple" => {
                Some(Arc::new(PhysicsMaterialSimple::read_fields(&o.fields, r)?))
            }
            "PhysicsMaterial" => Some(Arc::new(PlainMaterial)),
            _ => super::MATERIALS.read(o, r)?,
        })
    }
}

impl OsRef for MaterialRef {
    const CLASS: &'static str = "PhysicsMaterial";
    fn key(&self) -> Option<usize> {
        Some(Arc::as_ptr(self) as *const () as usize)
    }
}

/// The attributes of a [`GroupFilterTable`], whose table is private: they travel through its
/// binary state.
#[derive(Default)]
struct GroupFilterTableAttributes {
    num_sub_groups: u32,
    table: Vec<u8>,
}

os_class!(GroupFilterTableAttributes = "GroupFilterTable" {
    "mNumSubGroups": num_sub_groups,
    "mTable": table,
});

impl OsObject for Arc<dyn GroupFilter> {
    fn to_object(&self, w: &mut WriteContext) -> Object {
        if self.type_name() != std::any::type_name::<GroupFilterTable>() {
            return super::GROUP_FILTERS.write(&**self, w).unwrap_or_else(|| {
                w.fail(format!("Group filter {self:?} cannot be written"));
                Object {
                    class: "GroupFilter".into(),
                    fields: Fields::default(),
                }
            });
        }
        let mut state = Vec::new();
        self.save_binary_state(&mut state);
        let mut reader = StreamReader::new(&state);
        let inp: &mut dyn StreamIn = &mut reader;
        let attributes = GroupFilterTableAttributes {
            num_sub_groups: inp.read_value(),
            table: inp.read_value(),
        };
        attributes.to_object(w)
    }
    fn from_object(o: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
        let Some(a) = GroupFilterTableAttributes::from_object(o, r)? else {
            return super::GROUP_FILTERS.read(o, r);
        };
        let mut state = Vec::new();
        let out: &mut dyn StreamOut = &mut state;
        out.write(&a.num_sub_groups);
        out.write(&a.table);
        GroupFilterTable::restore_binary_state(&mut StreamReader::new(&state))
            .map(Some)
            .map_err(|e| ObjectStreamError::new(e.0))
    }
}

impl OsRef for Arc<dyn GroupFilter> {
    const CLASS: &'static str = "GroupFilter";
    fn key(&self) -> Option<usize> {
        Some(Arc::as_ptr(self) as *const () as usize)
    }
}

os_class!(CollisionGroup = "CollisionGroup" {
    "mGroupFilter": group_filter,
    "mGroupID": group_id,
    "mSubGroupID": sub_group_id,
});

os_class!(MassProperties = "MassProperties" {
    "mMass": mass,
    "mInertia": inertia as Mat44From3,
});

/// Object layers are streamed as `uint32` whatever their size.
pub(super) struct Layer;

impl Codec<ObjectLayer> for Layer {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::U32)
    }
    // Object layers are `u32` with `object-layer-u32`.
    #[allow(clippy::useless_conversion)]
    fn write(l: &ObjectLayer, _w: &mut WriteContext) -> Value {
        Value::U32(u32::from(*l))
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<ObjectLayer> {
        match v {
            Value::U32(l) => ObjectLayer::try_from(*l)
                .map_err(|_| ObjectStreamError::new(format!("Object layer {l} out of range"))),
            _ => Err(ObjectStreamError::new("Object layer is not a uint32")),
        }
    }
}

os_enum!(MotionType {
    Static = 0,
    Kinematic = 1,
    Dynamic = 2,
});

os_enum!(MotionQuality {
    Discrete = 0,
    LinearCast = 1,
});

os_enum!(OverrideMassProperties {
    CalculateMassAndInertia = 0,
    CalculateInertia = 1,
    MassAndInertiaProvided = 2,
});

impl OsField for AllowedDofs {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::U32)
    }
    fn write(&self, _w: &mut WriteContext) -> Value {
        Value::U32(u32::from(self.0))
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<Self> {
        match v {
            Value::U32(d) if *d <= u32::from(AllowedDofs::ALL.0) => Ok(AllowedDofs(*d as u8)),
            _ => Err(ObjectStreamError::new("Invalid allowed degrees of freedom")),
        }
    }
}

/// A body whose shape is still to be read.
fn shapeless_body() -> BodyCreationSettings {
    BodyCreationSettings::new(
        Arc::new(EmptyShape::new(glam::Vec3A::ZERO)),
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        0,
    )
}

os_class!(BodyCreationSettings = "BodyCreationSettings" {
    "mPosition": position,
    "mRotation": rotation,
    "mLinearVelocity": linear_velocity,
    "mAngularVelocity": angular_velocity,
    "mUserData": user_data,
    "mShape": (self) as BodyShape,
    "mCollisionGroup": collision_group,
    "mObjectLayer": object_layer as Layer,
    "mMotionType": motion_type,
    "mAllowedDOFs": allowed_dofs,
    "mAllowDynamicOrKinematic": allow_dynamic_or_kinematic,
    "mIsSensor": is_sensor,
    "mSensorDetectsStatic": collide_kinematic_vs_non_dynamic,
    "mUseManifoldReduction": use_manifold_reduction,
    "mApplyGyroscopicForce": apply_gyroscopic_force,
    "mMotionQuality": motion_quality,
    "mEnhancedInternalEdgeRemoval": enhanced_internal_edge_removal,
    "mAllowSleeping": allow_sleeping,
    "mFriction": friction,
    "mRestitution": restitution,
    "mLinearDamping": linear_damping,
    "mAngularDamping": angular_damping,
    "mMaxLinearVelocity": max_linear_velocity,
    "mMaxAngularVelocity": max_angular_velocity,
    "mGravityFactor": gravity_factor,
    "mNumVelocityStepsOverride": num_velocity_steps_override,
    "mNumPositionStepsOverride": num_position_steps_override,
    "mOverrideMassProperties": override_mass_properties,
    "mInertiaMultiplier": inertia_multiplier,
    "mMassPropertiesOverride": mass_properties_override,
} new = shapeless_body(); finish = |s| s.validate().map_err(|e| ObjectStreamError::new(e.0)););

os_class!(Vertex = "SoftBodySharedSettings::Vertex" {
    "mPosition": position,
    "mVelocity": velocity,
    "mInvMass": inv_mass,
} new = Vertex { position: Vec3::ZERO, velocity: Vec3::ZERO, inv_mass: 1.0 };);

os_class!(Face = "SoftBodySharedSettings::Face" {
    "mVertex": vertex,
    "mMaterialIndex": material_index,
} new = Face { vertex: [0; 3], material_index: 0 };);

os_class!(Edge = "SoftBodySharedSettings::Edge" {
    "mVertex": vertex,
    "mRestLength": rest_length,
    "mCompliance": compliance,
} new = Edge { vertex: [0; 2], rest_length: 1.0, compliance: 0.0 };);

os_class!(RodStretchShear = "SoftBodySharedSettings::RodStretchShear" {
    "mVertex": vertex,
    "mLength": length,
    "mInvMass": inv_mass,
    "mCompliance": compliance,
    "mBishop": bishop,
} new = RodStretchShear { vertex: [0; 2], length: 1.0, inv_mass: 1.0, compliance: 0.0, bishop: Quat::IDENTITY };);

os_class!(RodBendTwist = "SoftBodySharedSettings::RodBendTwist" {
    "mRod": rod,
    "mCompliance": compliance,
    "mOmega0": omega0,
} new = RodBendTwist { rod: [0; 2], compliance: 0.0, omega0: Quat::IDENTITY };);

os_class!(DihedralBend = "SoftBodySharedSettings::DihedralBend" {
    "mVertex": vertex,
    "mCompliance": compliance,
    "mInitialAngle": initial_angle,
} new = DihedralBend { vertex: [0; 4], compliance: 0.0, initial_angle: 0.0 };);

os_class!(Volume = "SoftBodySharedSettings::Volume" {
    "mVertex": vertex,
    "mSixRestVolume": six_rest_volume,
    "mCompliance": compliance,
} new = Volume { vertex: [0; 4], six_rest_volume: 1.0, compliance: 0.0 };);

os_class!(InvBind = "SoftBodySharedSettings::InvBind" {
    "mJointIndex": joint_index,
    "mInvBind": inv_bind,
} new = InvBind { joint_index: 0, inv_bind: Mat4::IDENTITY };);

os_class!(SkinWeight = "SoftBodySharedSettings::SkinWeight" {
    "mInvBindIndex": inv_bind_index,
    "mWeight": weight,
});

os_class!(Skinned = "SoftBodySharedSettings::Skinned" {
    "mVertex": vertex,
    "mWeights": weights,
    "mMaxDistance": max_distance,
    "mBackStopDistance": back_stop_distance,
    "mBackStopRadius": back_stop_radius,
} new = Skinned {
    vertex: 0,
    weights: Default::default(),
    max_distance: f32::MAX,
    back_stop_distance: f32::MAX,
    back_stop_radius: 40.0,
    normal_info: 0,
};);

os_class!(Lra = "SoftBodySharedSettings::LRA" {
    "mVertex": vertex,
    "mMaxDistance": max_distance,
} new = Lra { vertex: [0; 2], max_distance: 1.0 };);

os_class!(SoftBodySharedSettings = "SoftBodySharedSettings" {
    "mVertices": vertices,
    "mFaces": faces,
    "mEdgeConstraints": edge_constraints,
    "mDihedralBendConstraints": dihedral_bend_constraints,
    "mVolumeConstraints": volume_constraints,
    "mSkinnedConstraints": skinned_constraints,
    "mInvBindMatrices": inv_bind_matrices,
    "mLRAConstraints": lra_constraints,
    "mRodStretchShearConstraints": rod_stretch_shear_constraints,
    "mRodBendTwistConstraints": rod_bend_twist_constraints,
    "mMaterials": materials,
} finish = |s| if s.is_valid() {
    Ok(())
} else {
    Err(ObjectStreamError::new("Invalid soft body settings"))
};);

required_ref!(Arc<SoftBodySharedSettings>);

os_class!(SoftBodyCreationSettings = "SoftBodyCreationSettings" {
    "mSettings": settings,
    "mPosition": position,
    "mRotation": rotation,
    "mUserData": user_data,
    "mObjectLayer": object_layer as Layer,
    "mCollisionGroup": collision_group,
    "mNumIterations": num_iterations,
    "mLinearDamping": linear_damping,
    "mMaxLinearVelocity": max_linear_velocity,
    "mRestitution": restitution,
    "mFriction": friction,
    "mPressure": pressure,
    "mGravityFactor": gravity_factor,
    "mVertexRadius": vertex_radius,
    "mUpdatePosition": update_position,
    "mMakeRotationIdentity": make_rotation_identity,
    "mAllowSleeping": allow_sleeping,
    "mFacesDoubleSided": faces_double_sided,
} new = SoftBodyCreationSettings::new(Arc::default(), RVec3::ZERO, Quat::IDENTITY, 0);
finish = |s| s.validate().map_err(|e| ObjectStreamError::new(e.0)););

os_class!(ConnectedConstraint = "PhysicsScene::ConnectedConstraint" {
    "mSettings": settings,
    "mBody1": body1,
    "mBody2": body2,
} new = ConnectedConstraint {
    settings: AnyConstraintSettings::Point(Default::default()),
    body1: 0,
    body2: 0,
};);

os_class!(PhysicsScene = "PhysicsScene" {
    "mBodies": bodies,
    "mConstraints": constraints,
    "mSoftBodies": soft_bodies,
});
