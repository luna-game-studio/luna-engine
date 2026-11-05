//! Constraint settings, springs, motors and paths.

use std::any::Any;
use std::sync::Arc;

use super::fields::required_ref;
use super::{
    ClassDecl, Fields, Object, ObjectStreamError, OsClass, OsObject, OsRef, ReadContext, Result,
    WriteContext, abstract_decl, os_class, os_enum,
};
use crate::constraints::{
    AnyConstraintSettings, ConeConstraintSettings, ConstraintSettings, ConstraintSpace,
    DistanceConstraintSettings, FixedConstraintSettings, GearConstraintSettings, HermitePoint,
    HingeConstraintSettings, MotorSettings, PathConstraintPath, PathConstraintPathHermite,
    PathConstraintSettings, PathRotationConstraintType, PointConstraintSettings,
    PulleyConstraintSettings, RackAndPinionConstraintSettings, SixDofConstraintSettings,
    SliderConstraintSettings, SpringMode, SpringSettings, SwingTwistConstraintSettings, SwingType,
};

pub(super) fn class_decls(out: &mut Vec<ClassDecl>) {
    out.push(abstract_decl(
        "TwoBodyConstraintSettings",
        ConstraintSettings::declaration().attributes,
    ));
    out.push(abstract_decl("PathConstraintPath", Vec::new()));
    out.extend([
        ConstraintSettings::declaration(),
        SpringSettings::declaration(),
        MotorSettings::declaration(),
        PointConstraintSettings::declaration(),
        DistanceConstraintSettings::declaration(),
        FixedConstraintSettings::declaration(),
        HingeConstraintSettings::declaration(),
        SliderConstraintSettings::declaration(),
        ConeConstraintSettings::declaration(),
        SwingTwistConstraintSettings::declaration(),
        SixDofConstraintSettings::declaration(),
        PathConstraintSettings::declaration(),
        GearConstraintSettings::declaration(),
        RackAndPinionConstraintSettings::declaration(),
        PulleyConstraintSettings::declaration(),
        HermitePoint::declaration(),
        HermiteAttributes::declaration(),
    ]);
}

os_enum!(ConstraintSpace {
    LocalToBodyCom = 0,
    WorldSpace = 1,
});

os_enum!(SwingType { Cone = 0, Pyramid = 1 });

os_enum!(SpringMode {
    FrequencyAndDamping = 0,
    StiffnessAndDamping = 1,
    MassNormalizedStiffnessAndDamping = 2,
});

os_enum!(PathRotationConstraintType {
    Free = 0,
    ConstrainAroundTangent = 1,
    ConstrainAroundNormal = 2,
    ConstrainAroundBinormal = 3,
    ConstrainToPath = 4,
    FullyConstrained = 5,
});

os_class!(ConstraintSettings = "ConstraintSettings" {
    "mEnabled": enabled,
    "mDrawConstraintSize": draw_constraint_size,
    "mConstraintPriority": constraint_priority,
    "mNumVelocityStepsOverride": num_velocity_steps_override,
    "mNumPositionStepsOverride": num_position_steps_override,
    "mUserData": user_data,
});

os_class!(SpringSettings = "SpringSettings" {
    "mMode": mode,
    "mFrequency": frequency_or_stiffness,
    "mDamping": damping,
});

os_class!(MotorSettings = "MotorSettings" {
    "mSpringMode": spring_settings.mode,
    "mFrequency": spring_settings.frequency_or_stiffness,
    "mDamping": spring_settings.damping,
    "mMinForceLimit": min_force_limit,
    "mMaxForceLimit": max_force_limit,
    "mMinTorqueLimit": min_torque_limit,
    "mMaxTorqueLimit": max_torque_limit,
});

os_class!(PointConstraintSettings = "PointConstraintSettings" [common] {
    "mSpace": space,
    "mPoint1": point1,
    "mPoint2": point2,
});

os_class!(DistanceConstraintSettings = "DistanceConstraintSettings" [common] {
    "mSpace": space,
    "mPoint1": point1,
    "mPoint2": point2,
    "mMinDistance": min_distance,
    "mMaxDistance": max_distance,
    "mSpringMode": limits_spring_settings.mode,
    "mFrequency": limits_spring_settings.frequency_or_stiffness,
    "mDamping": limits_spring_settings.damping,
});

os_class!(FixedConstraintSettings = "FixedConstraintSettings" [common] {
    "mSpace": space,
    "mAutoDetectPoint": auto_detect_point,
    "mPoint1": point1,
    "mAxisX1": axis_x1,
    "mAxisY1": axis_y1,
    "mPoint2": point2,
    "mAxisX2": axis_x2,
    "mAxisY2": axis_y2,
});

os_class!(HingeConstraintSettings = "HingeConstraintSettings" [common] {
    "mSpace": space,
    "mPoint1": point1,
    "mHingeAxis1": hinge_axis1,
    "mNormalAxis1": normal_axis1,
    "mPoint2": point2,
    "mHingeAxis2": hinge_axis2,
    "mNormalAxis2": normal_axis2,
    "mLimitsMin": limits_min,
    "mLimitsMax": limits_max,
    "mLimitsSpringSettings": limits_spring_settings,
    "mMaxFrictionTorque": max_friction_torque,
    "mMotorSettings": motor_settings,
});

os_class!(SliderConstraintSettings = "SliderConstraintSettings" [common] {
    "mSpace": space,
    "mAutoDetectPoint": auto_detect_point,
    "mPoint1": point1,
    "mSliderAxis1": slider_axis1,
    "mNormalAxis1": normal_axis1,
    "mPoint2": point2,
    "mSliderAxis2": slider_axis2,
    "mNormalAxis2": normal_axis2,
    "mLimitsMin": limits_min,
    "mLimitsMax": limits_max,
    "mSpringMode": limits_spring_settings.mode,
    "mFrequency": limits_spring_settings.frequency_or_stiffness,
    "mDamping": limits_spring_settings.damping,
    "mMaxFrictionForce": max_friction_force,
    "mMotorSettings": motor_settings,
});

os_class!(ConeConstraintSettings = "ConeConstraintSettings" [common] {
    "mSpace": space,
    "mPoint1": point1,
    "mTwistAxis1": twist_axis1,
    "mPoint2": point2,
    "mTwistAxis2": twist_axis2,
    "mHalfConeAngle": half_cone_angle,
});

os_class!(SwingTwistConstraintSettings = "SwingTwistConstraintSettings" [common] {
    "mSpace": space,
    "mPosition1": position1,
    "mTwistAxis1": twist_axis1,
    "mPlaneAxis1": plane_axis1,
    "mPosition2": position2,
    "mTwistAxis2": twist_axis2,
    "mPlaneAxis2": plane_axis2,
    "mSwingType": swing_type,
    "mNormalHalfConeAngle": normal_half_cone_angle,
    "mPlaneHalfConeAngle": plane_half_cone_angle,
    "mTwistMinAngle": twist_min_angle,
    "mTwistMaxAngle": twist_max_angle,
    "mMaxFrictionTorque": max_friction_torque,
    "mSwingMotorSettings": swing_motor_settings,
    "mTwistMotorSettings": twist_motor_settings,
});

os_class!(SixDofConstraintSettings = "SixDOFConstraintSettings" [common] {
    "mSpace": space,
    "mPosition1": position1,
    "mAxisX1": axis_x1,
    "mAxisY1": axis_y1,
    "mPosition2": position2,
    "mAxisX2": axis_x2,
    "mAxisY2": axis_y2,
    "mMaxFriction": max_friction,
    "mSwingType": swing_type,
    "mLimitMin": limit_min,
    "mLimitMax": limit_max,
    "mLimitsSpringSettings": limits_spring_settings,
    "mMotorSettings": motor_settings,
});

os_class!(PathConstraintSettings = "PathConstraintSettings" [common] {
    "mPath": path,
    "mPathPosition": path_position,
    "mPathRotation": path_rotation,
    "mPathFraction": path_fraction,
    "mMaxFrictionForce": max_friction_force,
    "mPositionMotorSettings": position_motor_settings,
    "mRotationConstraintType": rotation_constraint_type,
});

os_class!(GearConstraintSettings = "GearConstraintSettings" [common] {
    "mSpace": space,
    "mHingeAxis1": hinge_axis1,
    "mHingeAxis2": hinge_axis2,
    "mRatio": ratio,
});

os_class!(RackAndPinionConstraintSettings = "RackAndPinionConstraintSettings" [common] {
    "mSpace": space,
    "mHingeAxis": hinge_axis,
    "mSliderAxis": slider_axis,
    "mRatio": ratio,
});

os_class!(PulleyConstraintSettings = "PulleyConstraintSettings" [common] {
    "mSpace": space,
    "mBodyPoint1": body_point1,
    "mFixedPoint1": fixed_point1,
    "mBodyPoint2": body_point2,
    "mFixedPoint2": fixed_point2,
    "mRatio": ratio,
    "mMinLength": min_length,
    "mMaxLength": max_length,
});

os_class!(HermitePoint = "PathConstraintPathHermite::Point" {
    "mPosition": position,
    "mTangent": tangent,
    "mNormal": normal,
} new = HermitePoint { position: glam::Vec3A::ZERO, tangent: glam::Vec3A::ZERO, normal: glam::Vec3A::ZERO };);

/// The attributes of a [`PathConstraintPathHermite`] (Jolt streams the points only, not
/// whether the path loops).
#[derive(Default)]
struct HermiteAttributes {
    points: Vec<HermitePoint>,
}

os_class!(HermiteAttributes = "PathConstraintPathHermite" { "mPoints": points });

impl OsObject for Arc<dyn PathConstraintPath> {
    fn to_object(&self, w: &mut WriteContext) -> Object {
        match (self.as_ref() as &dyn Any).downcast_ref::<PathConstraintPathHermite>() {
            Some(p) => HermiteAttributes {
                points: p.points().to_vec(),
            }
            .to_object(w),
            None => super::PATHS.write(&**self, w).unwrap_or_else(|| {
                w.fail(format!("Path {self:?} cannot be written"));
                Object {
                    class: "PathConstraintPath".into(),
                    fields: Fields::default(),
                }
            }),
        }
    }
    fn from_object(o: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
        let Some(a) = HermiteAttributes::from_object(o, r)? else {
            return super::PATHS.read(o, r);
        };
        let mut path = PathConstraintPathHermite::new();
        for p in a.points {
            path.add_point(p.position, p.tangent, p.normal);
        }
        if !crate::serialize::is_valid_hermite_path(path.points(), false) {
            return Err(ObjectStreamError::new("Invalid path"));
        }
        Ok(Some(Arc::new(path)))
    }
}

impl OsRef for Arc<dyn PathConstraintPath> {
    const CLASS: &'static str = "PathConstraintPath";
    fn key(&self) -> Option<usize> {
        Some(Arc::as_ptr(self) as *const () as usize)
    }
}

/// Picks the variant from the class name of the object.
macro_rules! any_constraint {
    ($($variant:ident($t:ty)),+ $(,)?) => {
        impl OsObject for AnyConstraintSettings {
            fn to_object(&self, w: &mut WriteContext) -> Object {
                match self {
                    $(AnyConstraintSettings::$variant(s) => s.to_object(w),)+
                    AnyConstraintSettings::User(s) => {
                        super::USER_CONSTRAINTS.write(&**s, w).unwrap_or_else(|| {
                            w.fail(format!("Constraint settings {s:?} cannot be written"));
                            Object {
                                class: "TwoBodyConstraintSettings".into(),
                                fields: Default::default(),
                            }
                        })
                    }
                }
            }
            fn from_object(o: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
                let settings = 'read: {
                    $(if o.class == <$t>::NAME {
                        break 'read Some(AnyConstraintSettings::$variant(<$t>::read_fields(&o.fields, r)?));
                    })+
                    let user = super::USER_CONSTRAINTS.read(o, r)?;
                    user.map(|s| AnyConstraintSettings::User(s.clone_box()))
                };
                if let Some(s) = &settings {
                    s.validate().map_err(|e| ObjectStreamError::new(e.0))?;
                }
                Ok(settings)
            }
        }
    };
}

any_constraint!(
    Point(PointConstraintSettings),
    Distance(DistanceConstraintSettings),
    Fixed(FixedConstraintSettings),
    Hinge(HingeConstraintSettings),
    Slider(SliderConstraintSettings),
    Cone(ConeConstraintSettings),
    SwingTwist(SwingTwistConstraintSettings),
    SixDof(SixDofConstraintSettings),
    Path(PathConstraintSettings),
    Gear(GearConstraintSettings),
    RackAndPinion(RackAndPinionConstraintSettings),
    Pulley(PulleyConstraintSettings),
);

/// Constraint settings are values, so every reference is an object of its own.
impl OsRef for AnyConstraintSettings {
    const CLASS: &'static str = "TwoBodyConstraintSettings";
    fn key(&self) -> Option<usize> {
        None
    }
}

required_ref!(AnyConstraintSettings);
