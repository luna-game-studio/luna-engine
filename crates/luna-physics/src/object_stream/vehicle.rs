//! Vehicle constraint settings with their wheels, controllers and power train.

use std::any::Any;
use std::sync::Arc;

use super::fields::required_ref;
use super::{
    ClassDecl, Codec, DataType, Fields, Object, ObjectStreamError, OsClass, OsObject, OsRef,
    ReadContext, Result, TypeDecl, Value, WriteContext, abstract_decl, os_class, os_enum,
};
use crate::vehicle::{
    CurvePoint, LinearCurve, MotorcycleControllerSettings, TrackedVehicleControllerSettings,
    TransmissionMode, VehicleAntiRollBar, VehicleConstraintSettings, VehicleControllerSettings,
    VehicleDifferentialSettings, VehicleEngineSettings, VehicleTrackSettings,
    VehicleTransmissionSettings, WheelSettings, WheelSettingsKind, WheelSettingsTv,
    WheelSettingsWv, WheeledVehicleControllerSettings,
};

pub(super) fn class_decls(out: &mut Vec<ClassDecl>) {
    out.push(abstract_decl("VehicleControllerSettings", Vec::new()));
    out.extend([
        CurvePoint::declaration(),
        LinearCurve::declaration(),
        VehicleEngineSettings::declaration(),
        VehicleTransmissionSettings::declaration(),
        VehicleDifferentialSettings::declaration(),
        VehicleTrackSettings::declaration(),
        VehicleAntiRollBar::declaration(),
        WheelSettings::declaration(),
        WheelSettingsWv::declaration(),
        WheelSettingsTv::declaration(),
        WheeledVehicleControllerSettings::declaration(),
        MotorcycleControllerSettings::declaration(),
        TrackedVehicleControllerSettings::declaration(),
        VehicleConstraintSettings::declaration(),
    ]);
}

/// An index Jolt keeps in an `int`.
pub(super) struct Int;

impl Codec<usize> for Int {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::Int)
    }
    fn write(i: &usize, _w: &mut WriteContext) -> Value {
        Value::Int(*i as i32)
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<usize> {
        match v {
            Value::Int(i) => usize::try_from(*i)
                .map_err(|_| ObjectStreamError::new(format!("Negative index {i}"))),
            _ => Err(ObjectStreamError::new("Index is not an int")),
        }
    }
}

impl<const N: usize> Codec<[usize; N]> for Int {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::Int).array_of()
    }
    fn write(a: &[usize; N], w: &mut WriteContext) -> Value {
        Value::Array(
            a.iter()
                .map(|i| <Int as Codec<usize>>::write(i, w))
                .collect(),
        )
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<[usize; N]> {
        let Value::Array(a) = v else {
            return Err(ObjectStreamError::new("Indices are not an array"));
        };
        if a.len() != N {
            return Err(ObjectStreamError::new(
                "Array has the wrong number of elements",
            ));
        }
        let mut out = [0; N];
        for (o, e) in out.iter_mut().zip(a) {
            *o = <Int as Codec<usize>>::read(e, r)?;
        }
        Ok(out)
    }
}

os_enum!(TransmissionMode { Auto = 0, Manual = 1 });

os_class!(CurvePoint = "LinearCurve::Point" {
    "mX": x,
    "mY": y,
} new = CurvePoint { x: 0.0, y: 0.0 };);

os_class!(LinearCurve = "LinearCurve" { "mPoints": points });

os_class!(VehicleEngineSettings = "VehicleEngineSettings" {
    "mMaxTorque": max_torque,
    "mMinRPM": min_rpm,
    "mMaxRPM": max_rpm,
    "mNormalizedTorque": normalized_torque,
    "mInertia": inertia,
    "mAngularDamping": angular_damping,
});

os_class!(VehicleTransmissionSettings = "VehicleTransmissionSettings" {
    "mMode": mode,
    "mGearRatios": gear_ratios,
    "mReverseGearRatios": reverse_gear_ratios,
    "mSwitchTime": switch_time,
    "mClutchReleaseTime": clutch_release_time,
    "mSwitchLatency": switch_latency,
    "mShiftUpRPM": shift_up_rpm,
    "mShiftDownRPM": shift_down_rpm,
    "mClutchStrength": clutch_strength,
});

os_class!(VehicleDifferentialSettings = "VehicleDifferentialSettings" {
    "mLeftWheel": left_wheel,
    "mRightWheel": right_wheel,
    "mDifferentialRatio": differential_ratio,
    "mLeftRightSplit": left_right_split,
    "mLimitedSlipRatio": limited_slip_ratio,
    "mEngineTorqueRatio": engine_torque_ratio,
});

os_class!(VehicleTrackSettings = "VehicleTrackSettings" {
    "mDrivenWheel": driven_wheel,
    "mWheels": wheels,
    "mInertia": inertia,
    "mAngularDamping": angular_damping,
    "mMaxBrakeTorque": max_brake_torque,
    "mDifferentialRatio": differential_ratio,
});

os_class!(VehicleAntiRollBar = "VehicleAntiRollBar" {
    "mLeftWheel": left_wheel as Int,
    "mRightWheel": right_wheel as Int,
    "mStiffness": stiffness,
});

os_class!(WheelSettings = "WheelSettings" {
    "mSuspensionForcePoint": suspension_force_point,
    "mPosition": position,
    "mSuspensionDirection": suspension_direction,
    "mSteeringAxis": steering_axis,
    "mWheelForward": wheel_forward,
    "mWheelUp": wheel_up,
    "mSuspensionMinLength": suspension_min_length,
    "mSuspensionMaxLength": suspension_max_length,
    "mSuspensionPreloadLength": suspension_preload_length,
    "mSuspensionSpringMode": suspension_spring.mode,
    "mSuspensionFrequency": suspension_spring.frequency_or_stiffness,
    "mSuspensionDamping": suspension_spring.damping,
    "mRadius": radius,
    "mWidth": width,
    "mEnableSuspensionForcePoint": enable_suspension_force_point,
});

os_class!(WheelSettingsWv = "WheelSettingsWV" [base] {
    "mInertia": inertia,
    "mAngularDamping": angular_damping,
    "mMaxSteerAngle": max_steer_angle,
    "mLongitudinalFriction": longitudinal_friction,
    "mLateralFriction": lateral_friction,
    "mMaxBrakeTorque": max_brake_torque,
    "mMaxHandBrakeTorque": max_hand_brake_torque,
});

os_class!(WheelSettingsTv = "WheelSettingsTV" [base] {
    "mLongitudinalFriction": longitudinal_friction,
    "mLateralFriction": lateral_friction,
});

impl OsObject for WheelSettingsKind {
    fn to_object(&self, w: &mut WriteContext) -> Object {
        match self {
            WheelSettingsKind::Base(s) => s.to_object(w),
            WheelSettingsKind::Wheeled(s) => s.to_object(w),
            WheelSettingsKind::Tracked(s) => s.to_object(w),
        }
    }
    fn from_object(o: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
        Ok(match o.class.as_str() {
            "WheelSettings" => Some(WheelSettingsKind::Base(WheelSettings::read_fields(
                &o.fields, r,
            )?)),
            "WheelSettingsWV" => Some(WheelSettingsKind::Wheeled(WheelSettingsWv::read_fields(
                &o.fields, r,
            )?)),
            "WheelSettingsTV" => Some(WheelSettingsKind::Tracked(WheelSettingsTv::read_fields(
                &o.fields, r,
            )?)),
            _ => None,
        })
    }
}

/// Wheel settings are values, so every reference is an object of its own.
impl OsRef for WheelSettingsKind {
    const CLASS: &'static str = "WheelSettings";
    fn key(&self) -> Option<usize> {
        None
    }
}

required_ref!(WheelSettingsKind);

os_class!(WheeledVehicleControllerSettings = "WheeledVehicleControllerSettings" {
    "mEngine": engine,
    "mTransmission": transmission,
    "mDifferentials": differentials,
    "mDifferentialLimitedSlipRatio": differential_limited_slip_ratio,
});

os_class!(MotorcycleControllerSettings = "MotorcycleControllerSettings" [wheeled] {
    "mMaxLeanAngle": max_lean_angle,
    "mLeanSpringConstant": lean_spring_constant,
    "mLeanSpringDamping": lean_spring_damping,
    "mLeanSpringIntegrationCoefficient": lean_spring_integration_coefficient,
    "mLeanSpringIntegrationCoefficientDecay": lean_spring_integration_coefficient_decay,
    "mLeanSmoothingFactor": lean_smoothing_factor,
});

os_class!(TrackedVehicleControllerSettings = "TrackedVehicleControllerSettings" {
    "mEngine": engine,
    "mTransmission": transmission,
    "mTracks": tracks,
});

impl OsObject for Arc<dyn VehicleControllerSettings> {
    fn to_object(&self, w: &mut WriteContext) -> Object {
        let any: &dyn Any = &**self;
        if let Some(s) = any.downcast_ref::<WheeledVehicleControllerSettings>() {
            s.to_object(w)
        } else if let Some(s) = any.downcast_ref::<MotorcycleControllerSettings>() {
            s.to_object(w)
        } else if let Some(s) = any.downcast_ref::<TrackedVehicleControllerSettings>() {
            s.to_object(w)
        } else if let Some(o) = super::VEHICLE_CONTROLLERS.write(&**self, w) {
            o
        } else {
            w.fail(format!(
                "Vehicle controller settings {self:?} cannot be written"
            ));
            Object {
                class: "VehicleControllerSettings".into(),
                fields: Fields::default(),
            }
        }
    }
    fn from_object(o: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
        let fields = &o.fields;
        Ok(match o.class.as_str() {
            "WheeledVehicleControllerSettings" => Some(Arc::new(
                WheeledVehicleControllerSettings::read_fields(fields, r)?,
            )),
            "MotorcycleControllerSettings" => Some(Arc::new(
                MotorcycleControllerSettings::read_fields(fields, r)?,
            )),
            "TrackedVehicleControllerSettings" => Some(Arc::new(
                TrackedVehicleControllerSettings::read_fields(fields, r)?,
            )),
            _ => super::VEHICLE_CONTROLLERS.read(o, r)?,
        })
    }
}

impl OsRef for Arc<dyn VehicleControllerSettings> {
    const CLASS: &'static str = "VehicleControllerSettings";
    fn key(&self) -> Option<usize> {
        Some(Arc::as_ptr(self) as *const () as usize)
    }
}

required_ref!(Arc<dyn VehicleControllerSettings>);

os_class!(VehicleConstraintSettings = "VehicleConstraintSettings" [common] {
    "mUp": up,
    "mForward": forward,
    "mMaxPitchRollAngle": max_pitch_roll_angle,
    "mWheels": wheels,
    "mAntiRollBars": anti_roll_bars,
    "mController": controller,
} finish = |s| s.validate().map_err(|e| ObjectStreamError::new(e.0)););
