use std::sync::Arc;

use super::*;
use crate::constraints::PathConstraintPathHermite;
use crate::math::{Quat, RVec3, Vec3A};
use crate::serialize::register_constraint_type;
use crate::stream::StreamReader;

/// Distinct values for every field, so a field written or read in the wrong place shows.
struct Values(f32);

impl Values {
    fn f(&mut self) -> f32 {
        self.0 += 1.25;
        self.0
    }
    fn v(&mut self) -> Vec3A {
        Vec3A::new(self.f(), -self.f(), self.f())
    }
    fn r(&mut self) -> RVec3 {
        crate::math::to_rvec3(self.v())
    }
    fn common(&mut self) -> ConstraintSettings {
        ConstraintSettings {
            enabled: false,
            constraint_priority: self.f() as u32,
            num_velocity_steps_override: 3,
            num_position_steps_override: 5,
            draw_constraint_size: self.f(),
            user_data: 0xdead_beef_1234,
        }
    }
    fn spring(&mut self) -> SpringSettings {
        SpringSettings::new(SpringMode::StiffnessAndDamping, self.f(), self.f())
    }
    fn motor(&mut self) -> MotorSettings {
        MotorSettings {
            spring_settings: SpringSettings::new(
                SpringMode::MassNormalizedStiffnessAndDamping,
                self.f(),
                self.f(),
            ),
            min_force_limit: -self.f(),
            max_force_limit: self.f(),
            min_torque_limit: -self.f(),
            max_torque_limit: self.f(),
        }
    }
}

fn all_settings() -> Vec<AnyConstraintSettings> {
    let mut x = Values(0.0);
    let local = ConstraintSpace::LocalToBodyCom;
    let mut path = PathConstraintPathHermite::new();
    path.add_point(Vec3A::ZERO, Vec3A::X, Vec3A::Y);
    path.add_point(Vec3A::new(2.0, 1.0, 0.0), Vec3A::X, Vec3A::Y);
    vec![
        PointConstraintSettings {
            common: x.common(),
            space: local,
            point1: x.r(),
            point2: x.r(),
        }
        .into(),
        DistanceConstraintSettings {
            common: x.common(),
            space: local,
            point1: x.r(),
            point2: x.r(),
            min_distance: x.f(),
            max_distance: x.f(),
            limits_spring_settings: x.spring(),
        }
        .into(),
        FixedConstraintSettings {
            common: x.common(),
            space: local,
            auto_detect_point: true,
            point1: x.r(),
            axis_x1: x.v(),
            axis_y1: x.v(),
            point2: x.r(),
            axis_x2: x.v(),
            axis_y2: x.v(),
        }
        .into(),
        HingeConstraintSettings {
            common: x.common(),
            space: local,
            point1: x.r(),
            hinge_axis1: x.v(),
            normal_axis1: x.v(),
            point2: x.r(),
            hinge_axis2: x.v(),
            normal_axis2: x.v(),
            limits_min: -x.f(),
            limits_max: x.f(),
            limits_spring_settings: x.spring(),
            max_friction_torque: x.f(),
            motor_settings: x.motor(),
        }
        .into(),
        SliderConstraintSettings {
            common: x.common(),
            space: local,
            auto_detect_point: true,
            point1: x.r(),
            slider_axis1: x.v(),
            normal_axis1: x.v(),
            point2: x.r(),
            slider_axis2: x.v(),
            normal_axis2: x.v(),
            limits_min: -x.f(),
            limits_max: x.f(),
            limits_spring_settings: x.spring(),
            max_friction_force: x.f(),
            motor_settings: x.motor(),
        }
        .into(),
        ConeConstraintSettings {
            common: x.common(),
            space: local,
            point1: x.r(),
            twist_axis1: x.v(),
            point2: x.r(),
            twist_axis2: x.v(),
            half_cone_angle: x.f(),
        }
        .into(),
        SwingTwistConstraintSettings {
            common: x.common(),
            space: local,
            position1: x.r(),
            twist_axis1: x.v(),
            plane_axis1: x.v(),
            position2: x.r(),
            twist_axis2: x.v(),
            plane_axis2: x.v(),
            swing_type: SwingType::Pyramid,
            normal_half_cone_angle: x.f(),
            plane_half_cone_angle: x.f(),
            twist_min_angle: -x.f(),
            twist_max_angle: x.f(),
            max_friction_torque: x.f(),
            swing_motor_settings: x.motor(),
            twist_motor_settings: x.motor(),
        }
        .into(),
        SixDofConstraintSettings {
            common: x.common(),
            space: local,
            position1: x.r(),
            axis_x1: x.v(),
            axis_y1: x.v(),
            position2: x.r(),
            axis_x2: x.v(),
            axis_y2: x.v(),
            max_friction: [(); 6].map(|_| x.f()),
            swing_type: SwingType::Pyramid,
            limit_min: [(); 6].map(|_| -x.f()),
            limit_max: [(); 6].map(|_| x.f()),
            limits_spring_settings: [(); 3].map(|_| x.spring()),
            motor_settings: [(); 6].map(|_| x.motor()),
        }
        .into(),
        PathConstraintSettings {
            common: x.common(),
            path: Some(Arc::new(path)),
            path_position: x.v(),
            path_rotation: Quat::from_rotation_y(x.f()),
            path_fraction: x.f(),
            max_friction_force: x.f(),
            position_motor_settings: x.motor(),
            rotation_constraint_type: PathRotationConstraintType::ConstrainAroundBinormal,
        }
        .into(),
        PathConstraintSettings::default().into(),
        GearConstraintSettings {
            common: x.common(),
            space: local,
            hinge_axis1: x.v(),
            hinge_axis2: x.v(),
            ratio: x.f(),
        }
        .into(),
        RackAndPinionConstraintSettings {
            common: x.common(),
            space: local,
            hinge_axis: x.v(),
            slider_axis: x.v(),
            ratio: x.f(),
        }
        .into(),
        PulleyConstraintSettings {
            common: x.common(),
            space: local,
            body_point1: x.r(),
            fixed_point1: x.r(),
            body_point2: x.r(),
            fixed_point2: x.r(),
            ratio: x.f(),
            min_length: x.f(),
            max_length: x.f(),
        }
        .into(),
    ]
}

#[test]
fn every_constraint_settings_type_round_trips() {
    let all = all_settings();
    let mut out = Vec::new();
    for s in &all {
        s.save_binary_state(&mut out);
    }
    let mut inp = StreamReader::new(&out);
    for s in &all {
        let r = AnyConstraintSettings::restore_binary_state(&mut inp).unwrap();
        assert_eq!(r.sub_type(), s.sub_type());
        assert_eq!(format!("{r:?}"), format!("{s:?}"));
    }
    assert!(inp.is_eof());
}

#[test]
fn cut_off_or_unknown_constraint_settings_are_rejected() {
    for s in all_settings() {
        let mut out = Vec::new();
        s.save_binary_state(&mut out);
        let mut inp = StreamReader::new(&out[..out.len() - 1]);
        assert!(AnyConstraintSettings::restore_binary_state(&mut inp).is_err());
    }
    // A vehicle has no settings here, and 200 is no type at all.
    for tag in [ConstraintSubType::Vehicle as u8, 200] {
        let mut inp = StreamReader::new(std::slice::from_ref(&tag));
        assert!(AnyConstraintSettings::restore_binary_state(&mut inp).is_err());
    }
}

/// Settings of a constraint type defined outside the built-in set.
#[derive(Clone, Debug)]
struct TetherSettings {
    common: ConstraintSettings,
    length: f32,
}

impl TwoBodyConstraintSettings for TetherSettings {
    fn create(&self, body1: &Body, body2: &Body) -> Box<dyn Constraint> {
        Box::new(Tether {
            base: crate::constraints::ConstraintBase::new(&self.common, body1, body2),
            length: self.length,
        })
    }
}

impl UserConstraintSettings for TetherSettings {
    fn sub_type(&self) -> ConstraintSubType {
        ConstraintSubType::User2
    }
    fn common(&self) -> &ConstraintSettings {
        &self.common
    }
    fn common_mut(&mut self) -> &mut ConstraintSettings {
        &mut self.common
    }
    fn clone_box(&self) -> Box<dyn UserConstraintSettings> {
        Box::new(self.clone())
    }
    fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.length);
    }
}

fn restore_tether(inp: &mut dyn StreamIn) -> Result<Box<dyn UserConstraintSettings>, RestoreError> {
    Ok(Box::new(TetherSettings {
        common: ConstraintSettings::default(),
        length: inp.read_value(),
    }))
}

/// A constraint that applies nothing and gives its settings back.
#[derive(Debug)]
struct Tether {
    base: crate::constraints::ConstraintBase,
    length: f32,
}

impl Constraint for Tether {
    fn base(&self) -> &crate::constraints::ConstraintBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut crate::constraints::ConstraintBase {
        &mut self.base
    }
    fn sub_type(&self) -> ConstraintSubType {
        ConstraintSubType::User2
    }
    fn constraint_to_body1_matrix(&self) -> crate::math::Affine3A {
        crate::math::Affine3A::IDENTITY
    }
    fn constraint_to_body2_matrix(&self) -> crate::math::Affine3A {
        crate::math::Affine3A::IDENTITY
    }
    fn notify_shape_changed(&mut self, _: crate::body::BodyId, _: Vec3A) {}
    fn reset_warm_start(&mut self) {}
    fn setup_velocity_constraint(&mut self, _: &Body, _: &Body, _: f32) {}
    fn warm_start_velocity_constraint(
        &mut self,
        _: &mut crate::constraints::ConstraintBody,
        _: &mut crate::constraints::ConstraintBody,
        _: f32,
    ) {
    }
    fn solve_velocity_constraint(
        &mut self,
        _: &mut crate::constraints::ConstraintBody,
        _: &mut crate::constraints::ConstraintBody,
        _: f32,
    ) -> bool {
        false
    }
    fn solve_position_constraint(
        &mut self,
        _: &mut crate::constraints::ConstraintBody,
        _: &mut crate::constraints::ConstraintBody,
        _: f32,
        _: f32,
    ) -> bool {
        false
    }
    fn user_settings(&self) -> Option<Box<dyn UserConstraintSettings>> {
        Some(Box::new(TetherSettings {
            common: self.constraint_settings(),
            length: self.length,
        }))
    }
}

#[test]
fn registered_user_constraint_settings_round_trip_and_unknown_ones_are_rejected() {
    let s = AnyConstraintSettings::User(Box::new(TetherSettings {
        common: Values(0.0).common(),
        length: 2.5,
    }));
    assert_eq!(s.sub_type(), ConstraintSubType::User2);
    let mut out = Vec::new();
    s.save_binary_state(&mut out);
    let unknown = AnyConstraintSettings::restore_binary_state(&mut StreamReader::new(&out));
    assert!(unknown.unwrap_err().0.contains("Unknown constraint type"));

    register_constraint_type::<TetherSettings>(restore_tether);
    let r = AnyConstraintSettings::restore_binary_state(&mut StreamReader::new(&out)).unwrap();
    assert_eq!(format!("{r:?}"), format!("{s:?}"));
    for len in [1, out.len() - 1] {
        let mut inp = StreamReader::new(&out[..len]);
        assert!(AnyConstraintSettings::restore_binary_state(&mut inp).is_err());
    }
}

#[test]
fn user_constraints_give_their_settings_back_and_path_constraints_do_not() {
    let body = Body::fixed_to_world();
    let tether = TetherSettings {
        common: Values(0.0).common(),
        length: 2.5,
    };
    let taken = AnyConstraintSettings::from_constraint(&*tether.create(body, body)).unwrap();
    let AnyConstraintSettings::User(user) = &taken else {
        panic!("{taken:?}");
    };
    assert_eq!(format!("{user:?}"), format!("{tether:?}"));
    // As in the reference engine, a path constraint cannot give its settings back.
    let mut path = PathConstraintPathHermite::new();
    path.add_point(Vec3A::ZERO, Vec3A::X, Vec3A::Y);
    path.add_point(Vec3A::X, Vec3A::X, Vec3A::Y);
    let path = PathConstraintSettings {
        path: Some(Arc::new(path)),
        ..Default::default()
    };
    assert!(AnyConstraintSettings::from_constraint(&*path.create(body, body)).is_none());
}
