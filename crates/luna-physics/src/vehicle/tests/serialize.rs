//! Binary save and restore of vehicle settings.

use std::sync::Arc;

use crate::constraints::{ConstraintSettings, SpringMode, SpringSettings};
use crate::math::Vec3A;
use crate::serialize::register_vehicle_controller_type;
use crate::stream::{StreamIn, StreamOut, StreamReader};
use crate::vehicle::{
    LinearCurve, MotorcycleControllerSettings, TrackedVehicleControllerSettings, TransmissionMode,
    VehicleAntiRollBar, VehicleConstraintSettings, VehicleController, VehicleControllerSettings,
    VehicleDifferentialSettings, VehicleEngineSettings, VehicleTrackSettings,
    VehicleTransmissionSettings, WheelSettings, WheelSettingsKind, WheelSettingsTv,
    WheelSettingsWv, WheeledVehicleControllerSettings,
};

/// Distinct values for every field, so a field written or read in the wrong place shows. They
/// are valid: directions are normalized, ratios and limits in range.
struct Values(f32);

impl Values {
    fn f(&mut self) -> f32 {
        self.0 += 1.25;
        self.0
    }
    /// A wheel index: every vehicle here has two wheels.
    fn i(&mut self) -> usize {
        self.f() as usize % 2
    }
    fn v(&mut self) -> Vec3A {
        Vec3A::new(self.f(), -self.f(), self.f())
    }
    fn curve(&mut self) -> LinearCurve {
        LinearCurve::new(&[(self.f(), self.f()), (self.f(), self.f())])
    }
    fn wheel(&mut self) -> WheelSettings {
        WheelSettings {
            position: self.v(),
            suspension_force_point: self.v(),
            suspension_direction: self.v().normalize(),
            steering_axis: self.v().normalize(),
            wheel_up: self.v().normalize(),
            wheel_forward: self.v().normalize(),
            suspension_min_length: self.f(),
            suspension_max_length: self.f(),
            suspension_preload_length: self.f(),
            suspension_spring: SpringSettings::new(
                SpringMode::StiffnessAndDamping,
                self.f(),
                self.f(),
            ),
            radius: self.f(),
            width: self.f(),
            enable_suspension_force_point: true,
        }
    }
    fn engine(&mut self) -> VehicleEngineSettings {
        VehicleEngineSettings {
            max_torque: self.f(),
            min_rpm: self.f(),
            max_rpm: self.f(),
            normalized_torque: self.curve(),
            inertia: self.f(),
            angular_damping: self.f(),
        }
    }
    fn transmission(&mut self) -> VehicleTransmissionSettings {
        VehicleTransmissionSettings {
            mode: TransmissionMode::Manual,
            gear_ratios: vec![self.f(), self.f(), self.f()],
            reverse_gear_ratios: vec![-self.f()],
            switch_time: self.f(),
            clutch_release_time: self.f(),
            switch_latency: self.f(),
            shift_down_rpm: self.f(),
            shift_up_rpm: self.f(),
            clutch_strength: self.f(),
        }
    }
    fn wheeled(&mut self) -> WheeledVehicleControllerSettings {
        WheeledVehicleControllerSettings {
            engine: self.engine(),
            transmission: self.transmission(),
            differentials: vec![
                VehicleDifferentialSettings {
                    left_wheel: Some(self.i()),
                    right_wheel: None,
                    differential_ratio: self.f(),
                    left_right_split: self.f() / 100.0,
                    limited_slip_ratio: self.f(),
                    engine_torque_ratio: 1.0,
                },
                VehicleDifferentialSettings::default(),
            ],
            differential_limited_slip_ratio: self.f(),
        }
    }
    fn vehicle(
        &mut self,
        controller: Arc<dyn VehicleControllerSettings>,
    ) -> VehicleConstraintSettings {
        VehicleConstraintSettings {
            common: ConstraintSettings {
                enabled: false,
                constraint_priority: self.f() as u32,
                num_velocity_steps_override: 3,
                num_position_steps_override: 5,
                draw_constraint_size: self.f(),
                user_data: 0xdead_beef_1234,
            },
            up: self.v().normalize(),
            forward: self.v().normalize(),
            max_pitch_roll_angle: self.f(),
            wheels: Vec::new(),
            anti_roll_bars: vec![
                VehicleAntiRollBar {
                    left_wheel: self.i(),
                    right_wheel: self.i(),
                    stiffness: self.f(),
                },
                VehicleAntiRollBar::default(),
            ],
            controller,
        }
    }
}

pub(crate) fn all_vehicles() -> Vec<VehicleConstraintSettings> {
    let mut x = Values(0.0);
    let wheeled = x.wheeled();
    let mut car = x.vehicle(Arc::new(wheeled.clone()));
    for _ in 0..2 {
        let w = WheelSettingsWv {
            base: x.wheel(),
            inertia: x.f(),
            angular_damping: x.f(),
            max_steer_angle: x.f() / 100.0,
            longitudinal_friction: x.curve(),
            lateral_friction: x.curve(),
            max_brake_torque: x.f(),
            max_hand_brake_torque: x.f(),
        };
        car.wheels.push(w.into());
    }
    let motorcycle = MotorcycleControllerSettings {
        wheeled,
        max_lean_angle: x.f(),
        lean_spring_constant: x.f(),
        lean_spring_damping: x.f(),
        lean_spring_integration_coefficient: x.f(),
        lean_spring_integration_coefficient_decay: x.f(),
        lean_smoothing_factor: x.f(),
    };
    let mut bike = x.vehicle(Arc::new(motorcycle));
    bike.wheels = car.wheels.clone();
    let tracks = [0, 1].map(|_| VehicleTrackSettings {
        driven_wheel: x.i(),
        wheels: vec![x.i(), x.i()],
        inertia: x.f(),
        angular_damping: x.f(),
        max_brake_torque: x.f(),
        differential_ratio: x.f(),
    });
    let tracked = TrackedVehicleControllerSettings {
        engine: x.engine(),
        transmission: x.transmission(),
        tracks,
    };
    let mut tank = x.vehicle(Arc::new(tracked));
    for _ in 0..2 {
        let w = WheelSettingsTv {
            base: x.wheel(),
            longitudinal_friction: x.f(),
            lateral_friction: x.f(),
        };
        tank.wheels.push(w.into());
    }
    vec![car, bike, tank]
}

#[test]
fn wheeled_motorcycle_and_tracked_vehicle_settings_round_trip() {
    let all = all_vehicles();
    let mut out = Vec::new();
    for s in &all {
        s.save_binary_state(&mut out);
    }
    let mut inp = StreamReader::new(&out);
    for s in &all {
        let r = VehicleConstraintSettings::restore_binary_state(&mut inp).unwrap();
        assert_eq!(format!("{r:?}"), format!("{s:?}"));
    }
    assert!(inp.is_eof());
}

#[test]
fn cut_off_vehicle_settings_are_rejected() {
    for s in all_vehicles() {
        let mut out = Vec::new();
        s.save_binary_state(&mut out);
        for len in [0, out.len() / 2, out.len() - 1] {
            let mut inp = StreamReader::new(&out[..len]);
            assert!(VehicleConstraintSettings::restore_binary_state(&mut inp).is_err());
        }
    }
}

/// A controller from outside the built-in set, which registers how to restore its settings.
#[derive(Debug)]
struct HoverControllerSettings {
    lift: f32,
}

impl VehicleControllerSettings for HoverControllerSettings {
    fn construct_controller(&self, _wheels: &[WheelSettingsKind]) -> Box<dyn VehicleController> {
        unreachable!("only serialized")
    }
    fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.lift);
    }
}

fn restore_hover(
    inp: &mut dyn StreamIn,
) -> Result<Arc<dyn VehicleControllerSettings>, crate::serialize::RestoreError> {
    Ok(Arc::new(HoverControllerSettings {
        lift: inp.read_value(),
    }))
}

#[test]
fn a_registered_controller_type_round_trips_and_an_unknown_one_is_rejected() {
    let s = VehicleConstraintSettings {
        controller: Arc::new(HoverControllerSettings { lift: 9.5 }),
        wheels: vec![WheelSettingsKind::Base(Values(0.0).wheel())],
        ..Default::default()
    };
    let mut out = Vec::new();
    s.save_binary_state(&mut out);
    let unknown = VehicleConstraintSettings::restore_binary_state(&mut StreamReader::new(&out));
    assert!(
        unknown
            .unwrap_err()
            .0
            .contains("Unknown vehicle controller type")
    );

    register_vehicle_controller_type::<HoverControllerSettings>(restore_hover);
    let r = VehicleConstraintSettings::restore_binary_state(&mut StreamReader::new(&out)).unwrap();
    assert_eq!(format!("{r:?}"), format!("{s:?}"));
}

fn restores(s: &VehicleConstraintSettings) -> bool {
    let mut out = Vec::new();
    s.save_binary_state(&mut out);
    VehicleConstraintSettings::restore_binary_state(&mut StreamReader::new(&out)).is_ok()
}

#[test]
fn wheel_indices_out_of_range_and_wheels_the_controller_cannot_drive_are_rejected() {
    let [car, _, tank] = all_vehicles().try_into().unwrap();
    assert!(restores(&car) && restores(&tank));

    let mut bar = car.clone();
    bar.anti_roll_bars[0].right_wheel = 2;
    assert!(!restores(&bar));

    let mut wheeled = Values(0.0).wheeled();
    wheeled.differentials[0].left_wheel = Some(2);
    let differential = VehicleConstraintSettings {
        controller: Arc::new(wheeled),
        ..car.clone()
    };
    assert!(!restores(&differential));

    for (driven, wheel) in [(2, 0), (0, 2)] {
        let mut x = Values(0.0);
        let track = VehicleTrackSettings {
            driven_wheel: driven,
            wheels: vec![wheel, 1],
            ..Default::default()
        };
        let tracked = TrackedVehicleControllerSettings {
            engine: x.engine(),
            transmission: x.transmission(),
            tracks: [track.clone(), track],
        };
        let bad = VehicleConstraintSettings {
            controller: Arc::new(tracked),
            ..tank.clone()
        };
        assert!(!restores(&bad));
    }

    // A wheel that turns with no track.
    let mut loose = tank.clone();
    loose.wheels.push(tank.wheels[0].clone());
    assert!(!restores(&loose));

    let mut kinds = tank;
    kinds.wheels.push(car.wheels[0].clone());
    assert!(!restores(&kinds));
    let mut none = car;
    none.wheels.clear();
    assert!(!restores(&none));
}
