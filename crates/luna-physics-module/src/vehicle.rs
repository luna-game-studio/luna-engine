//! Vehicles as entities: a chassis `RigidBody` entity holding `Vehicle` (and optionally
//! `VehicleEngine` and `VehicleTransmission`), its wheels child entities holding `VehicleWheel`.
//! The chassis is driven through `VehicleInput` and reports `VehicleState`; each wheel reports
//! its pose in its `Transform` (relative to the chassis) and its contact in `WheelState`.

use std::collections::BTreeMap;
use std::sync::Arc;

use luna_ecs::{ChangeCursor, Disabled, Entity, Hierarchy, Prefab, Registry, component};
use luna_physics::body::{Body, BodyId};
use luna_physics::constraints::ConstraintId;
use luna_physics::math::{Quat, Vec3A, to_vec3a};
use luna_physics::shape::{BoxShape, OffsetCenterOfMassShape, ShapeRef};
use luna_physics::step::PhysicsStepListener;
use luna_physics::stream::StreamReader;
use luna_physics::vehicle::{
    LinearCurve, MotorcycleController, MotorcycleControllerSettings, TrackedVehicleController,
    TrackedVehicleControllerSettings, TransmissionMode, VehicleAntiRollBar, VehicleCollisionTester,
    VehicleCollisionTesterCastCylinder, VehicleCollisionTesterCastSphere,
    VehicleCollisionTesterRay, VehicleConstraint, VehicleConstraintSettings,
    VehicleControllerSettings, VehicleDifferentialSettings, VehicleEngineSettings,
    VehicleStepListener, VehicleTransmissionSettings, WheelSettings, WheelSettingsKind,
    WheelSettingsTv, WheelSettingsWv, WheeledVehicleController, WheeledVehicleControllerSettings,
};
use luna_physics::world::PhysicsWorld;
use luna_platform::log;
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::joint::{spring_of, spring_parts};
use crate::{MotionType, Physics, RigidBody, Velocity, spawn_owned_shape};

/// The vehicle kinds, in the order of `Vehicle::kind`.
pub const VEHICLE_KINDS: [&str; 3] = ["car", "motorcycle", "tank"];

/// Blob of piecewise linear curves (see [`curves_bytes`]): on a chassis the engine's normalized
/// torque by normalized RPM, on a wheel its longitudinal friction by slip ratio, then its lateral
/// friction by slip angle (degrees). Jolt's curves without it.
pub const CURVES_BLOB: &str = "luna-physics-module::curves";

/// Differentials and anti-roll bars a vehicle can have, numbered from 1.
pub const MAX_DIFFERENTIALS: usize = 4;

component! {
    /// A vehicle of `luna.physics` on this entity's dynamic `RigidBody` (the chassis), made at
    /// the next sync-in with its wheels: the children holding [`VehicleWheel`], in child order.
    /// `kind` indexes [`VEHICLE_KINDS`]: a car, a motorcycle (it leans into turns) or a tank (two
    /// tracks; a wheel's `side` is its track). `up` and `forward` are chassis-space directions;
    /// up stays within `max_pitch_roll_angle` of world up (rad; π: no limit). `tester` finds the
    /// ground under the wheels in the chassis' layer: 0 a ray, 1 a sphere of radius
    /// `tester_radius`, 2 a cylinder with `tester_radius` as its convex radius fraction.
    /// Differential `n` (1 to [`MAX_DIFFERENTIALS`]) drives the wheels whose `differential` is
    /// `n`, with the `n - 1`th `differential_*` values; the `engine_torque_ratio`s of the driven
    /// differentials add up to 1, and `differential_limited_slip_ratio` limits the speed ratio
    /// between differentials. Anti-roll bar `n` joins the left and right wheel whose
    /// `anti_roll_bar` is `n`. Motorcycles read the lean fields, tanks the track fields. The
    /// engine and the gear box are `VehicleEngine` and `VehicleTransmission` on this entity
    /// (the kind's defaults without them), the engine's torque curve its [`CURVES_BLOB`].
    /// Editing any of these, a wheel or the children makes the vehicle again; removing this
    /// component or despawning the entity removes it; losing the chassis body detaches it.
    pub struct Vehicle {
        pub kind: u32,
        pub up: [f32; 3],
        pub forward: [f32; 3],
        pub max_pitch_roll_angle: f32,
        pub tester: u32,
        pub tester_radius: f32,
        pub differential_ratio: [f32; MAX_DIFFERENTIALS],
        pub differential_left_right_split: [f32; MAX_DIFFERENTIALS],
        pub differential_limited_slip: [f32; MAX_DIFFERENTIALS],
        pub differential_engine_torque_ratio: [f32; MAX_DIFFERENTIALS],
        pub differential_limited_slip_ratio: f32,
        pub anti_roll_bar_stiffness: [f32; MAX_DIFFERENTIALS],
        pub max_lean_angle: f32,
        pub lean_spring_constant: f32,
        pub lean_spring_damping: f32,
        pub lean_spring_integration_coefficient: f32,
        pub lean_spring_integration_coefficient_decay: f32,
        pub lean_smoothing_factor: f32,
        pub track_inertia: f32,
        pub track_angular_damping: f32,
        pub track_max_brake_torque: f32,
        pub track_differential_ratio: f32,
    }
}

impl Default for Vehicle {
    /// Jolt's defaults, a ray tester.
    fn default() -> Self {
        let c = VehicleConstraintSettings::default();
        let d = VehicleDifferentialSettings::default();
        let m = MotorcycleControllerSettings::default();
        let t = &TrackedVehicleControllerSettings::default().tracks[0];
        Vehicle {
            kind: 0,
            up: c.up.to_array(),
            forward: c.forward.to_array(),
            max_pitch_roll_angle: c.max_pitch_roll_angle,
            tester: 0,
            tester_radius: 0.05,
            differential_ratio: [d.differential_ratio; MAX_DIFFERENTIALS],
            differential_left_right_split: [d.left_right_split; MAX_DIFFERENTIALS],
            differential_limited_slip: [d.limited_slip_ratio; MAX_DIFFERENTIALS],
            differential_engine_torque_ratio: [d.engine_torque_ratio; MAX_DIFFERENTIALS],
            differential_limited_slip_ratio: m.wheeled.differential_limited_slip_ratio,
            anti_roll_bar_stiffness: [VehicleAntiRollBar::default().stiffness; MAX_DIFFERENTIALS],
            max_lean_angle: m.max_lean_angle,
            lean_spring_constant: m.lean_spring_constant,
            lean_spring_damping: m.lean_spring_damping,
            lean_spring_integration_coefficient: m.lean_spring_integration_coefficient,
            lean_spring_integration_coefficient_decay: m.lean_spring_integration_coefficient_decay,
            lean_smoothing_factor: m.lean_smoothing_factor,
            track_inertia: t.inertia,
            track_angular_damping: t.angular_damping,
            track_max_brake_torque: t.max_brake_torque,
            track_differential_ratio: t.differential_ratio,
        }
    }
}

component! {
    /// A vehicle's engine: torque in N m, RPM range, inertia (kg m²) and angular damping.
    pub struct VehicleEngine {
        pub max_torque: f32,
        pub min_rpm: f32,
        pub max_rpm: f32,
        pub inertia: f32,
        pub angular_damping: f32,
    }
}

impl VehicleEngine {
    fn of(s: &VehicleEngineSettings) -> Self {
        VehicleEngine {
            max_torque: s.max_torque,
            min_rpm: s.min_rpm,
            max_rpm: s.max_rpm,
            inertia: s.inertia,
            angular_damping: s.angular_damping,
        }
    }

    fn settings(&self, mut s: VehicleEngineSettings) -> VehicleEngineSettings {
        s.max_torque = self.max_torque;
        s.min_rpm = self.min_rpm;
        s.max_rpm = self.max_rpm;
        s.inertia = self.inertia;
        s.angular_damping = self.angular_damping;
        s
    }
}

impl Default for VehicleEngine {
    /// The car's engine.
    fn default() -> Self {
        Self::of(&VehicleEngineSettings::default())
    }
}

component! {
    /// A vehicle's gear box: `mode` 0 shifts automatically, 1 manually; `gear_ratios` and
    /// `reverse_gear_ratios` end at the first 0; times in seconds, RPMs where it shifts up and
    /// down, and how strongly the clutch couples the engine.
    pub struct VehicleTransmission {
        pub mode: u32,
        pub gear_ratios: [f32; 8],
        pub reverse_gear_ratios: [f32; 4],
        pub switch_time: f32,
        pub clutch_release_time: f32,
        pub switch_latency: f32,
        pub shift_up_rpm: f32,
        pub shift_down_rpm: f32,
        pub clutch_strength: f32,
    }
}

/// `v` padded with zeros; `None` when it is longer than `N` or holds a 0.
fn padded<const N: usize>(v: &[f32]) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    (v.len() <= N && !v.contains(&0.0)).then(|| {
        out[..v.len()].copy_from_slice(v);
        out
    })
}

fn until_zero(v: &[f32]) -> Vec<f32> {
    v.iter().copied().take_while(|&r| r != 0.0).collect()
}

impl VehicleTransmission {
    fn of(s: &VehicleTransmissionSettings) -> Result<Self, String> {
        Ok(VehicleTransmission {
            mode: (s.mode == TransmissionMode::Manual) as u32,
            gear_ratios: padded(&s.gear_ratios)
                .ok_or("`gear_ratios` holds up to 8 ratios other than 0")?,
            reverse_gear_ratios: padded(&s.reverse_gear_ratios)
                .ok_or("`reverse_gear_ratios` holds up to 4 ratios other than 0")?,
            switch_time: s.switch_time,
            clutch_release_time: s.clutch_release_time,
            switch_latency: s.switch_latency,
            shift_up_rpm: s.shift_up_rpm,
            shift_down_rpm: s.shift_down_rpm,
            clutch_strength: s.clutch_strength,
        })
    }

    fn settings(&self) -> Result<VehicleTransmissionSettings, String> {
        Ok(VehicleTransmissionSettings {
            mode: match self.mode {
                0 => TransmissionMode::Auto,
                1 => TransmissionMode::Manual,
                m => return Err(format!("transmission `mode` {m} is neither 0 nor 1")),
            },
            gear_ratios: until_zero(&self.gear_ratios),
            reverse_gear_ratios: until_zero(&self.reverse_gear_ratios),
            switch_time: self.switch_time,
            clutch_release_time: self.clutch_release_time,
            switch_latency: self.switch_latency,
            shift_up_rpm: self.shift_up_rpm,
            shift_down_rpm: self.shift_down_rpm,
            clutch_strength: self.clutch_strength,
        })
    }
}

impl Default for VehicleTransmission {
    /// The car's gear box.
    fn default() -> Self {
        Self::of(&VehicleTransmissionSettings::default()).expect("Jolt's gear box fits")
    }
}

component! {
    /// A wheel of the vehicle on its parent entity. Where it attaches (`position`, chassis
    /// space), the suspension (direction, force point, lengths, spring mode and
    /// `[frequency or stiffness, damping]`), steering axis, the wheel's own up and forward, its
    /// radius and width (m). Car and motorcycle wheels: inertia, damping, steering, brake and
    /// hand brake torque. Tank wheels: the track's friction. `side` is 0 left, 1 right (a tank's
    /// track); `differential` and `anti_roll_bar` name the differential and anti-roll bar the
    /// wheel belongs to (0 none); `driven` marks the wheel that drives a tank's track (else its
    /// last wheel).
    pub struct VehicleWheel {
        pub position: [f32; 3],
        pub suspension_force_point: [f32; 3],
        pub suspension_direction: [f32; 3],
        pub steering_axis: [f32; 3],
        pub wheel_up: [f32; 3],
        pub wheel_forward: [f32; 3],
        pub suspension_min_length: f32,
        pub suspension_max_length: f32,
        pub suspension_preload_length: f32,
        pub suspension_spring_mode: u32,
        pub suspension_spring: [f32; 2],
        pub radius: f32,
        pub width: f32,
        pub enable_suspension_force_point: bool,
        pub inertia: f32,
        pub angular_damping: f32,
        pub max_steer_angle: f32,
        pub max_brake_torque: f32,
        pub max_hand_brake_torque: f32,
        pub longitudinal_friction: f32,
        pub lateral_friction: f32,
        pub side: u32,
        pub differential: u32,
        pub anti_roll_bar: u32,
        pub driven: bool,
    }
}

impl Default for VehicleWheel {
    /// Jolt's defaults.
    fn default() -> Self {
        let w = WheelSettingsWv::default();
        let t = WheelSettingsTv::default();
        let b = &w.base;
        let (mode, spring) = spring_parts(&b.suspension_spring);
        VehicleWheel {
            position: b.position.to_array(),
            suspension_force_point: b.suspension_force_point.to_array(),
            suspension_direction: b.suspension_direction.to_array(),
            steering_axis: b.steering_axis.to_array(),
            wheel_up: b.wheel_up.to_array(),
            wheel_forward: b.wheel_forward.to_array(),
            suspension_min_length: b.suspension_min_length,
            suspension_max_length: b.suspension_max_length,
            suspension_preload_length: b.suspension_preload_length,
            suspension_spring_mode: mode,
            suspension_spring: spring,
            radius: b.radius,
            width: b.width,
            enable_suspension_force_point: b.enable_suspension_force_point,
            inertia: w.inertia,
            angular_damping: w.angular_damping,
            max_steer_angle: w.max_steer_angle,
            max_brake_torque: w.max_brake_torque,
            max_hand_brake_torque: w.max_hand_brake_torque,
            longitudinal_friction: t.longitudinal_friction,
            lateral_friction: t.lateral_friction,
            side: 0,
            differential: 0,
            anti_roll_bar: 0,
            driven: false,
        }
    }
}

impl VehicleWheel {
    /// Its settings for a vehicle of `kind`, with the friction `curves` of a car or motorcycle.
    fn settings(&self, kind: u32, curves: Vec<LinearCurve>) -> Result<WheelSettingsKind, String> {
        let a = Vec3A::from_array;
        let base = WheelSettings {
            position: a(self.position),
            suspension_force_point: a(self.suspension_force_point),
            suspension_direction: a(self.suspension_direction),
            steering_axis: a(self.steering_axis),
            wheel_up: a(self.wheel_up),
            wheel_forward: a(self.wheel_forward),
            suspension_min_length: self.suspension_min_length,
            suspension_max_length: self.suspension_max_length,
            suspension_preload_length: self.suspension_preload_length,
            suspension_spring: spring_of(self.suspension_spring_mode, self.suspension_spring)?,
            radius: self.radius,
            width: self.width,
            enable_suspension_force_point: self.enable_suspension_force_point,
        };
        if kind == TANK {
            return Ok(WheelSettingsTv {
                base,
                longitudinal_friction: self.longitudinal_friction,
                lateral_friction: self.lateral_friction,
            }
            .into());
        }
        let mut w = WheelSettingsWv {
            base,
            inertia: self.inertia,
            angular_damping: self.angular_damping,
            max_steer_angle: self.max_steer_angle,
            max_brake_torque: self.max_brake_torque,
            max_hand_brake_torque: self.max_hand_brake_torque,
            ..Default::default()
        };
        let mut curves = curves.into_iter();
        if let Some(c) = curves.next() {
            w.longitudinal_friction = c;
        }
        if let Some(c) = curves.next() {
            w.lateral_friction = c;
        }
        Ok(w.into())
    }
}

component! {
    /// The driver: `forward` -1..1 (negative reverses), `right` -1..1 steering, `brake` and
    /// `hand_brake` 0..1. A tank turns on the spot with `right` alone.
    pub struct VehicleInput {
        pub forward: f32,
        pub right: f32,
        pub brake: f32,
        pub hand_brake: f32,
    }
}

impl Default for VehicleInput {
    fn default() -> Self {
        VehicleInput {
            forward: 0.0,
            right: 0.0,
            brake: 0.0,
            hand_brake: 0.0,
        }
    }
}

component! {
    /// The vehicle after the last fixed step it was awake in: engine RPM, gear (negative
    /// reverse, 0 neutral), speed along its forward axis (m/s), how many wheels touch the ground
    /// and `status`: [`VehicleState::LIVE`], [`VehicleState::DETACHED`] (the chassis has no
    /// body) or [`VehicleState::INVALID`] (the components make no vehicle; the reason is logged).
    pub struct VehicleState {
        pub engine_rpm: f32,
        pub gear: i32,
        pub speed: f32,
        pub wheels_in_contact: u32,
        pub status: u32,
    }
    flags: OUTPUT
}

impl VehicleState {
    pub const LIVE: u32 = 1;
    pub const DETACHED: u32 = 2;
    pub const INVALID: u32 = 3;
}

impl Default for VehicleState {
    fn default() -> Self {
        VehicleState {
            engine_rpm: 0.0,
            gear: 0,
            speed: 0.0,
            wheels_in_contact: 0,
            status: 0,
        }
    }
}

component! {
    /// A wheel after the last fixed step its vehicle was awake in: the entity it touches, its
    /// suspension length (m), its spin (rad/s), how far it has turned around its axle and how
    /// far it is steered (rad). The wheel's `Transform` holds its pose relative to the chassis,
    /// with the axle along local Y.
    pub struct WheelState {
        pub contact_entity: Option<Entity>,
        pub suspension_length: f32,
        pub angular_velocity: f32,
        pub rotation_angle: f32,
        pub steer_angle: f32,
        pub contact: bool,
    }
    flags: OUTPUT
}

impl Default for WheelState {
    fn default() -> Self {
        WheelState {
            contact_entity: None,
            suspension_length: 0.0,
            angular_velocity: 0.0,
            rotation_angle: 0.0,
            steer_angle: 0.0,
            contact: false,
        }
    }
}

const MOTORCYCLE: u32 = 1;
const TANK: u32 = 2;

/// The bytes of [`CURVES_BLOB`]: per curve a u32 point count, then each point's x and y as f32,
/// little endian.
pub fn curves_bytes(curves: &[LinearCurve]) -> Vec<u8> {
    let mut out = Vec::new();
    for c in curves {
        out.extend((c.points.len() as u32).to_le_bytes());
        for p in &c.points {
            out.extend(p.x.to_le_bytes());
            out.extend(p.y.to_le_bytes());
        }
    }
    out
}

/// Reads [`curves_bytes`]; refuses cut-off bytes and curves whose x does not ascend.
pub fn curves_from_bytes(bytes: &[u8]) -> Result<Vec<LinearCurve>, String> {
    let mut words = bytes.chunks(4).map(|w| {
        w.try_into()
            .map(u32::from_le_bytes)
            .map_err(|_| "the curves are cut off".to_string())
    });
    let mut curves = Vec::new();
    while let Some(n) = words.next() {
        let mut c = LinearCurve::default();
        for _ in 0..n? {
            let mut next = || {
                words
                    .next()
                    .unwrap_or(Err("the curves are cut off".into()))
                    .map(f32::from_bits)
            };
            let (x, y) = (next()?, next()?);
            if !(x.is_finite() && y.is_finite()) || c.points.last().is_some_and(|p| p.x >= x) {
                return Err("curve points need finite values in ascending x".into());
            }
            c.add_point(x, y);
        }
        curves.push(c);
    }
    Ok(curves)
}

fn curves_of(registry: &Registry, e: Entity) -> Result<Vec<LinearCurve>, String> {
    match registry
        .blob_id(CURVES_BLOB)
        .and_then(|b| registry.blob(e, b))
    {
        Some(bytes) => {
            curves_from_bytes(bytes).map_err(|err| format!("entity {}: {err}", e.to_bits()))
        }
        None => Ok(Vec::new()),
    }
}

/// The wheel indices in `wheels` whose `group` is `n`: (left, right).
fn pair(
    wheels: &[VehicleWheel],
    group: impl Fn(&VehicleWheel) -> u32,
    n: u32,
    what: &str,
) -> Result<[Option<usize>; 2], String> {
    let mut sides = [None, None];
    for (i, w) in wheels.iter().enumerate().filter(|(_, w)| group(w) == n) {
        let side = sides
            .get_mut(w.side as usize)
            .ok_or_else(|| format!("a wheel's `side` is {}, neither 0 nor 1", w.side))?;
        if side.replace(i).is_some() {
            return Err(format!("{what} {n} has two wheels on side {}", w.side));
        }
    }
    Ok(sides)
}

/// What a vehicle is made of.
struct Built {
    settings: VehicleConstraintSettings,
    tester: Arc<dyn VehicleCollisionTester>,
    wheels: Vec<Entity>,
}

fn tagged(registry: &Registry, e: Entity) -> bool {
    registry.get::<Prefab>(e).is_some() || registry.get::<Disabled>(e).is_some()
}

/// The vehicle settings of chassis `e` (body `body`) from its components and wheel children.
fn build(registry: &Registry, e: Entity, v: &Vehicle, body: &Body) -> Result<Built, String> {
    if v.kind > TANK {
        return Err(format!("`kind` {} is past the last kind 2", v.kind));
    }
    let wheels: Vec<Entity> = registry
        .children(e)
        .filter(|&c| registry.get::<VehicleWheel>(c).is_some() && !tagged(registry, c))
        .collect();
    if wheels.is_empty() {
        return Err("a vehicle needs a child entity holding VehicleWheel".into());
    }
    let ws: Vec<VehicleWheel> = wheels
        .iter()
        .map(|&w| *registry.get::<VehicleWheel>(w).unwrap())
        .collect();
    let mut settings = Vec::with_capacity(ws.len());
    for (w, &we) in ws.iter().zip(&wheels) {
        settings.push(w.settings(v.kind, curves_of(registry, we)?)?);
    }
    if let Some(w) = ws.iter().find(|w| {
        w.side > 1
            || w.differential as usize > MAX_DIFFERENTIALS
            || w.anti_roll_bar as usize > MAX_DIFFERENTIALS
    }) {
        return Err(format!(
            "a wheel's `side` is 0 or 1 and its `differential` and `anti_roll_bar` at most {MAX_DIFFERENTIALS}, not {}, {} and {}",
            w.side, w.differential, w.anti_roll_bar
        ));
    }
    let (default_engine, default_transmission) = if v.kind == TANK {
        let d = TrackedVehicleControllerSettings::default();
        (d.engine, d.transmission)
    } else {
        let d = WheeledVehicleControllerSettings::default();
        (d.engine, d.transmission)
    };
    let mut engine = match registry.get::<VehicleEngine>(e) {
        Some(c) => c.settings(default_engine),
        None => default_engine,
    };
    if let Some(c) = curves_of(registry, e)?.into_iter().next() {
        engine.normalized_torque = c;
    }
    let transmission = match registry.get::<VehicleTransmission>(e) {
        Some(t) => t.settings()?,
        None => default_transmission,
    };
    let mut anti_roll_bars = Vec::new();
    for n in 1..=MAX_DIFFERENTIALS as u32 {
        match pair(&ws, |w| w.anti_roll_bar, n, "anti-roll bar")? {
            [None, None] => {}
            [Some(left_wheel), Some(right_wheel)] => anti_roll_bars.push(VehicleAntiRollBar {
                left_wheel,
                right_wheel,
                stiffness: v.anti_roll_bar_stiffness[n as usize - 1],
            }),
            _ => return Err(format!("anti-roll bar {n} needs a left and a right wheel")),
        }
    }
    let controller: Arc<dyn VehicleControllerSettings> = if v.kind == TANK {
        let mut c = TrackedVehicleControllerSettings {
            engine,
            transmission,
            ..Default::default()
        };
        for (side, track) in c.tracks.iter_mut().enumerate() {
            track.wheels = (0..ws.len())
                .filter(|&i| ws[i].side as usize == side)
                .collect();
            track.driven_wheel = track
                .wheels
                .iter()
                .copied()
                .find(|&i| ws[i].driven)
                .or(track.wheels.last().copied())
                .ok_or("a tank needs wheels on both sides")?;
            track.inertia = v.track_inertia;
            track.angular_damping = v.track_angular_damping;
            track.max_brake_torque = v.track_max_brake_torque;
            track.differential_ratio = v.track_differential_ratio;
        }
        Arc::new(c)
    } else {
        let mut differentials = Vec::new();
        for n in 1..=MAX_DIFFERENTIALS as u32 {
            let [left_wheel, right_wheel] = pair(&ws, |w| w.differential, n, "differential")?;
            if left_wheel.is_none() && right_wheel.is_none() {
                continue;
            }
            let i = n as usize - 1;
            differentials.push(VehicleDifferentialSettings {
                left_wheel,
                right_wheel,
                differential_ratio: v.differential_ratio[i],
                left_right_split: v.differential_left_right_split[i],
                limited_slip_ratio: v.differential_limited_slip[i],
                engine_torque_ratio: v.differential_engine_torque_ratio[i],
            });
        }
        let wheeled = WheeledVehicleControllerSettings {
            engine,
            transmission,
            differentials,
            differential_limited_slip_ratio: v.differential_limited_slip_ratio,
        };
        if v.kind == MOTORCYCLE {
            Arc::new(MotorcycleControllerSettings {
                wheeled,
                max_lean_angle: v.max_lean_angle,
                lean_spring_constant: v.lean_spring_constant,
                lean_spring_damping: v.lean_spring_damping,
                lean_spring_integration_coefficient: v.lean_spring_integration_coefficient,
                lean_spring_integration_coefficient_decay: v
                    .lean_spring_integration_coefficient_decay,
                lean_smoothing_factor: v.lean_smoothing_factor,
            })
        } else {
            Arc::new(wheeled)
        }
    };
    let settings = VehicleConstraintSettings {
        up: Vec3A::from_array(v.up),
        forward: Vec3A::from_array(v.forward),
        max_pitch_roll_angle: v.max_pitch_roll_angle,
        wheels: settings,
        anti_roll_bars,
        controller,
        ..Default::default()
    };
    // The settings' own checks run when they are read back.
    let mut bytes = Vec::new();
    settings.save_binary_state(&mut bytes);
    VehicleConstraintSettings::restore_binary_state(&mut StreamReader::new(&bytes)).map_err(
        |_| {
            "the settings are out of range (directions not normalized, suspension lengths out of \
             order, a gear box that cannot shift, the driven differentials' engine torque ratios \
             not adding up to 1, ...)"
                .to_string()
        },
    )?;
    let layer = body.object_layer();
    let r = v.tester_radius;
    let tester: Arc<dyn VehicleCollisionTester> = match v.tester {
        0 => Arc::new(VehicleCollisionTesterRay::with_layer(layer)),
        1 if r.is_finite() && r > 0.0 => {
            Arc::new(VehicleCollisionTesterCastSphere::with_layer(layer, r))
        }
        2 if (0.0..=1.0).contains(&r) => {
            Arc::new(VehicleCollisionTesterCastCylinder::new(layer, r))
        }
        t => {
            return Err(format!(
                "`tester` {t} with `tester_radius` {r}: 0 a ray, 1 a sphere (radius above 0), 2 a cylinder (fraction 0 to 1)"
            ));
        }
    };
    Ok(Built {
        settings,
        tester,
        wheels,
    })
}

pub(crate) struct VehicleObject {
    pub id: ConstraintId,
    listener: Arc<dyn PhysicsStepListener>,
    /// Creation order, which is the order of the step listeners.
    seq: u64,
    input: VehicleInput,
    body: BodyId,
    /// The wheel entities, in the vehicle's wheel order.
    wheels: Vec<Entity>,
    /// Whether the chassis was awake at the last sync-out (or the vehicle is new).
    awake: bool,
}

/// Where sync-in stopped reading the change logs that describe vehicles, and the vehicles that
/// wait for a chassis body or for valid components.
#[derive(Default)]
pub(crate) struct VehicleSync {
    cursors: Option<Vec<ChangeCursor>>,
    waiting: BTreeMap<Entity, u32>,
}

fn track(registry: &mut Registry) -> Vec<ChangeCursor> {
    let ids = [
        registry.register::<Vehicle>(),
        registry.register::<VehicleEngine>(),
        registry.register::<VehicleTransmission>(),
        registry.register::<VehicleWheel>(),
        registry.register::<Hierarchy>(),
    ];
    let mut cursors: Vec<ChangeCursor> = ids
        .into_iter()
        .map(|id| registry.track_changes(id))
        .collect();
    let curves = registry.register_blob(CURVES_BLOB);
    cursors.push(registry.track_blob_changes(curves));
    cursors
}

/// A chassis box of half extents `h` with its center of mass lowered to its bottom.
fn chassis(h: Vec3A) -> ShapeRef {
    Arc::new(OffsetCenterOfMassShape::new(
        Arc::new(BoxShape::new(h, 0.05)),
        Vec3A::new(0.0, -h.y, 0.0),
    ))
}

fn engine(f: &Fields, mut e: VehicleEngineSettings) -> Result<VehicleEngine, String> {
    e.max_torque = f.f32_in("max_torque", e.max_torque, 0.0, 1.0e6)?;
    e.min_rpm = f.f32_in("min_rpm", e.min_rpm, 0.0, 1.0e5)?;
    e.max_rpm = f.f32_in("max_rpm", e.max_rpm, e.min_rpm, 1.0e5)?;
    Ok(VehicleEngine::of(&e))
}

fn transmission(
    f: &Fields,
    mut t: VehicleTransmissionSettings,
) -> Result<VehicleTransmission, String> {
    t.mode = f.choice(
        "transmission",
        t.mode,
        &[
            ("auto", TransmissionMode::Auto),
            ("manual", TransmissionMode::Manual),
        ],
    )?;
    if let Some(g) = f.get("gear_ratios") {
        t.gear_ratios = g
            .as_array()
            .and_then(|a| a.iter().map(crate::args::num).collect::<Option<Vec<_>>>())
            .filter(|g| !g.is_empty())
            .ok_or("`settings.gear_ratios` must be a list of numbers")?;
    }
    t.shift_up_rpm = f.f32_in("shift_up_rpm", t.shift_up_rpm, 0.0, 1.0e5)?;
    t.shift_down_rpm = f.f32_in("shift_down_rpm", t.shift_down_rpm, 0.0, 1.0e5)?;
    t.clutch_strength = f.f32_in("clutch_strength", t.clutch_strength, 0.0, 1.0e6)?;
    VehicleTransmission::of(&t).map_err(|e| format!("`settings.{}", &e[1..]))
}

/// A vehicle's components before it exists.
struct Recipe {
    shape: ShapeRef,
    mass: f32,
    vehicle: Vehicle,
    engine: VehicleEngine,
    transmission: VehicleTransmission,
    wheels: Vec<VehicleWheel>,
}

/// Jolt's sample car: 4 wheels, front steering, back hand brake, anti-roll bars.
fn car(f: &Fields) -> Result<Recipe, String> {
    let half = f.vec3("half_extents", Vec3A::new(0.9, 0.2, 2.0))?;
    let radius = f.f32_in("wheel_radius", 0.3, 0.01, 10.0)?;
    let width = f.f32_in("wheel_width", 0.1, 0.01, 10.0)?;
    let min_len = f.f32_in("suspension_min_length", 0.3, 0.0, 10.0)?;
    let max_len = f.f32_in("suspension_max_length", 0.5, min_len, 10.0)?;
    let steer = f.f32_in("max_steering_angle", 30f32.to_radians(), 0.0, 1.5)?;
    let four_wheel_drive = f.bool("four_wheel_drive", false)?;
    let anti_roll = f.bool("anti_roll_bars", true)? as u32;
    let (x, z, y) = (half.x, half.z - 0.6, -0.18 * half.y / 0.2);
    let wheel = |x: f32, z: f32, front: bool| VehicleWheel {
        position: [x, y, z],
        radius,
        width,
        suspension_min_length: min_len,
        suspension_max_length: max_len,
        max_steer_angle: if front { steer } else { 0.0 },
        max_hand_brake_torque: if front { 0.0 } else { 4000.0 },
        side: (x < 0.0) as u32,
        differential: if front {
            1
        } else {
            2 * four_wheel_drive as u32
        },
        anti_roll_bar: anti_roll * if front { 1 } else { 2 },
        ..Default::default()
    };
    let d = WheeledVehicleControllerSettings::default();
    let mut vehicle = Vehicle {
        kind: 0,
        max_pitch_roll_angle: 60f32.to_radians(),
        ..Default::default()
    };
    if four_wheel_drive {
        vehicle.differential_engine_torque_ratio[..2].fill(0.5);
    }
    (vehicle.tester, vehicle.tester_radius) = match f.str("tester")?.unwrap_or("sphere") {
        "ray" => (0, 0.0),
        "sphere" => (1, 0.5 * width),
        "cylinder" => (2, 0.1),
        t => {
            return Err(format!(
                "`settings.tester` must be ray, sphere or cylinder, not {t}"
            ));
        }
    };
    Ok(Recipe {
        shape: chassis(half),
        mass: f.f32_in("mass", 1500.0, 1.0, 1.0e6)?,
        vehicle,
        engine: engine(f, d.engine)?,
        transmission: transmission(f, d.transmission)?,
        wheels: vec![
            wheel(x, z, true),
            wheel(-x, z, true),
            wheel(x, -z, false),
            wheel(-x, -z, false),
        ],
    })
}

/// Jolt's motorcycle sample: a leaning two wheeler driven at the back.
fn motorcycle(f: &Fields) -> Result<Recipe, String> {
    let half = Vec3A::new(0.2, 0.3, 0.4);
    let caster = 30f32.to_radians();
    let direction = Vec3A::new(0.0, -1.0, caster.tan()).normalize();
    let wheel = |z: f32, steer: f32, brake: f32, spring: f32| VehicleWheel {
        position: [0.0, -0.9 * half.y, z],
        max_steer_angle: steer,
        max_brake_torque: brake,
        suspension_spring: [spring, VehicleWheel::default().suspension_spring[1]],
        radius: 0.31,
        width: 0.05,
        suspension_min_length: 0.3,
        suspension_max_length: 0.5,
        ..Default::default()
    };
    let front = VehicleWheel {
        suspension_direction: direction.to_array(),
        steering_axis: (-direction).to_array(),
        ..wheel(0.75, 30f32.to_radians(), 500.0, 1.5)
    };
    let back = VehicleWheel {
        side: 1,
        differential: 1,
        ..wheel(-0.75, 0.0, 250.0, 2.0)
    };
    let mut vehicle = Vehicle {
        kind: MOTORCYCLE,
        max_pitch_roll_angle: 60f32.to_radians(),
        tester: 2,
        tester_radius: 1.0,
        ..Default::default()
    };
    vehicle.differential_ratio[0] = 1.93 * 40.0 / 16.0;
    let e = VehicleEngineSettings {
        max_torque: 150.0,
        min_rpm: 1000.0,
        max_rpm: 10000.0,
        ..Default::default()
    };
    let t = VehicleTransmissionSettings {
        shift_down_rpm: 2000.0,
        shift_up_rpm: 8000.0,
        gear_ratios: vec![2.27, 1.63, 1.3, 1.09, 0.96, 0.88],
        reverse_gear_ratios: vec![-4.0],
        clutch_strength: 2.0,
        ..Default::default()
    };
    Ok(Recipe {
        shape: chassis(half),
        mass: f.f32_in("mass", 240.0, 1.0, 1.0e6)?,
        vehicle,
        engine: engine(f, e)?,
        transmission: transmission(f, t)?,
        wheels: vec![front, back],
    })
}

/// Jolt's tank sample without turret: two tracks of 9 wheels.
fn tank(f: &Fields) -> Result<Recipe, String> {
    let half = Vec3A::new(1.7, 0.5, 3.2);
    let positions = [
        (0.0, 2.95),
        (-0.3, 2.1),
        (-0.3, 1.4),
        (-0.3, 0.7),
        (-0.3, 0.0),
        (-0.3, -0.7),
        (-0.3, -1.4),
        (-0.3, -2.1),
        (0.0, -2.75),
    ];
    let last = positions.len() - 1;
    let mut wheels = Vec::new();
    for side in 0..2 {
        for (i, &(y, z)) in positions.iter().enumerate() {
            let x = if side == 0 { half.x } else { -half.x };
            wheels.push(VehicleWheel {
                position: [x, y, z],
                radius: 0.3,
                width: 0.1,
                suspension_min_length: 0.3,
                suspension_max_length: if i == 0 || i == last { 0.3 } else { 0.5 },
                suspension_spring: [1.0, VehicleWheel::default().suspension_spring[1]],
                side,
                driven: i == last,
                ..Default::default()
            });
        }
    }
    let d = TrackedVehicleControllerSettings::default();
    Ok(Recipe {
        shape: chassis(half),
        mass: f.f32_in("mass", 4000.0, 1.0, 1.0e6)?,
        vehicle: Vehicle {
            kind: TANK,
            max_pitch_roll_angle: 60f32.to_radians(),
            ..Default::default()
        },
        engine: engine(f, d.engine)?,
        transmission: transmission(f, d.transmission)?,
        wheels,
    })
}

/// Spawns a vehicle of `kind` at `position` (see `physics.vehicle.create`): the chassis entity
/// with its shape and wheel children, made at once.
pub fn create_vehicle(
    registry: &mut Registry,
    kind: &str,
    position: Vec3A,
    rotation: Quat,
    settings: Option<&Value>,
) -> Result<Entity, String> {
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    let f = Fields::new(settings, "settings")?;
    let recipe = match kind {
        "car" => car(&f)?,
        "motorcycle" => motorcycle(&f)?,
        "tank" => tank(&f)?,
        k => {
            return Err(format!(
                "unknown vehicle kind `{k}`; one of {}",
                VEHICLE_KINDS.join(", ")
            ));
        }
    };
    f.finish()?;
    let e = registry.spawn((
        Transform {
            translation: position.to_array(),
            rotation: rotation.to_array(),
            scale: [1.0; 3],
        },
        Velocity::default(),
        recipe.vehicle,
        recipe.engine,
        recipe.transmission,
        VehicleInput::default(),
        VehicleState::default(),
    ));
    let shape = spawn_owned_shape(registry, &recipe.shape, e);
    let body = RigidBody {
        mass: recipe.mass,
        ..RigidBody::new(shape, MotionType::Dynamic)
    };
    registry.insert(e, (body,));
    for w in recipe.wheels {
        let wheel = registry.spawn((Transform::IDENTITY, w, WheelState::default()));
        registry
            .attach(wheel, e, None)
            .expect("a new entity attaches under a live one");
    }
    crate::sync_in(registry);
    if registry.get::<VehicleState>(e).map(|s| s.status) != Some(VehicleState::LIVE) {
        registry.despawn(e);
        crate::sync_in(registry);
        return Err("the vehicle could not be made (is the physics world full?)".into());
    }
    Ok(e)
}

/// Gives the vehicles of a rebuilt world their step listeners again, in creation order.
pub(crate) fn add_step_listeners(physics: &mut Physics) {
    let mut vehicles: Vec<&mut VehicleObject> = physics.objects.vehicles.values_mut().collect();
    vehicles.sort_by_key(|v| v.seq);
    for v in vehicles {
        v.listener = Arc::new(VehicleStepListener { constraint: v.id });
        physics.world.add_step_listener(v.listener.clone());
    }
}

/// The vehicle entities in step listener order.
pub(crate) fn listener_order(physics: &Physics) -> Vec<Entity> {
    let mut vehicles: Vec<(u64, Entity)> = physics
        .objects
        .vehicles
        .iter()
        .map(|(&e, v)| (v.seq, e))
        .collect();
    vehicles.sort_unstable();
    vehicles.into_iter().map(|(_, e)| e).collect()
}

/// Gives the vehicles new step listeners (for their constraint ids now), those in `order` first
/// in that order, then the others in their order.
pub(crate) fn listen_in_order(physics: &mut Physics, order: &[Entity]) {
    let rank = |e: &Entity| order.iter().position(|o| o == e).unwrap_or(usize::MAX);
    let mut vehicles: Vec<(usize, u64, Entity)> = physics
        .objects
        .vehicles
        .iter()
        .map(|(e, v)| (rank(e), v.seq, *e))
        .collect();
    vehicles.sort_unstable();
    for (seq, (_, _, e)) in vehicles.into_iter().enumerate() {
        let v = physics.objects.vehicles.get_mut(&e).unwrap();
        physics.world.remove_step_listener(&v.listener);
        v.seq = seq as u64;
    }
    add_step_listeners(physics);
}

fn remove(physics: &mut Physics, v: &VehicleObject) {
    physics.world.remove_step_listener(&v.listener);
    if physics.world.constraints().contains(v.id) {
        physics.world.remove_constraint(v.id);
    }
}

/// Detaches the vehicles whose constraint was removed with their chassis body; the next vehicle
/// sync makes them again once the chassis has a body.
pub(crate) fn prune(physics: &mut Physics) {
    let gone: Vec<Entity> = physics
        .objects
        .vehicles
        .iter()
        .filter(|(_, v)| !physics.world.constraints().contains(v.id))
        .map(|(&e, _)| e)
        .collect();
    for e in gone {
        let v = physics.objects.vehicles.remove(&e).unwrap();
        remove(physics, &v);
        physics
            .objects
            .vehicle_sync
            .waiting
            .insert(e, VehicleState::DETACHED);
    }
}

fn vehicle_mut(physics: &mut Physics, id: ConstraintId) -> &mut VehicleConstraint {
    physics
        .world
        .constraint_as_mut::<VehicleConstraint>(id)
        .expect("vehicles stay in the world")
}

/// Makes, remakes and removes the vehicles whose components, wheels or children changed since
/// the last sync-in, and retries those waiting for a chassis body, in entity order; then applies
/// changed driver input (waking the vehicle when it should move). Runs after the bodies synced.
pub(crate) fn sync_in(registry: &mut Registry, physics: &mut Physics) {
    prune(physics);
    let sync = &mut physics.objects.vehicle_sync;
    let logged = match &mut sync.cursors {
        Some(cursors) => {
            let mut all = Vec::new();
            let complete = cursors.iter_mut().all(|c| match registry.read_changes(c) {
                Some(log) => {
                    all.extend_from_slice(log);
                    true
                }
                None => false,
            });
            complete.then_some(all)
        }
        None => {
            sync.cursors = Some(track(registry));
            None
        }
    };
    let vehicles = &physics.objects.vehicles;
    let waiting = &physics.objects.vehicle_sync.waiting;
    let known = |e: &Entity| {
        registry.get::<Vehicle>(*e).is_some() || vehicles.contains_key(e) || waiting.contains_key(e)
    };
    let mut dirty: Vec<Entity> = match logged {
        Some(logged) => {
            let wheel_of: BTreeMap<Entity, Entity> = vehicles
                .iter()
                .flat_map(|(&v, o)| o.wheels.iter().map(move |&w| (w, v)))
                .collect();
            let mut found = Vec::new();
            for e in logged {
                found.push(e);
                found.extend(registry.contains(e).then(|| registry.parent(e)).flatten());
                found.extend(wheel_of.get(&e));
            }
            found.retain(known);
            found
        }
        None => {
            let mut all: Vec<Entity> = vehicles.keys().chain(waiting.keys()).copied().collect();
            registry
                .query::<(Entity, &Vehicle)>()
                .for_each(registry, |(e, _)| all.push(e));
            all
        }
    };
    dirty.extend(
        waiting
            .iter()
            .filter(|&(_, &s)| s == VehicleState::DETACHED)
            .map(|(&e, _)| e),
    );
    dirty.sort_unstable();
    dirty.dedup();
    for e in dirty {
        sync_vehicle(registry, physics, e);
    }
    let changed: Vec<(ConstraintId, VehicleInput)> = physics
        .objects
        .vehicles
        .iter_mut()
        .filter_map(|(&e, v)| {
            let input = *registry.get::<VehicleInput>(e)?;
            (input != v.input).then(|| {
                v.input = input;
                (v.id, input)
            })
        })
        .collect();
    for (id, i) in changed {
        let v = vehicle_mut(physics, id);
        let body = v.vehicle_body();
        if let Some(c) = v.controller_as_mut::<MotorcycleController>() {
            c.set_driver_input(i.forward, i.right, i.brake, i.hand_brake);
        } else if let Some(c) = v.controller_as_mut::<WheeledVehicleController>() {
            c.set_driver_input(i.forward, i.right, i.brake, i.hand_brake);
        } else if let Some(c) = v.controller_as_mut::<TrackedVehicleController>() {
            let (forward, left, right) = tank_tracks(i.forward, i.right);
            c.set_driver_input(forward, left, right, i.brake.max(i.hand_brake));
        }
        if i != VehicleInput::default() {
            physics.world.activate_body(body);
        }
    }
}

/// Brings the vehicle of chassis `e` in line with its components.
fn sync_vehicle(registry: &mut Registry, physics: &mut Physics, e: Entity) {
    if let Some(old) = physics.objects.vehicles.remove(&e) {
        remove(physics, &old);
    }
    physics.objects.vehicle_sync.waiting.remove(&e);
    let Some(v) = registry
        .get::<Vehicle>(e)
        .copied()
        .filter(|_| !tagged(registry, e))
    else {
        if registry.contains(e) && registry.get::<VehicleState>(e).is_some() {
            registry.remove::<VehicleState>(e);
        }
        return;
    };
    let status = match make(registry, physics, e, &v) {
        Ok(made) => {
            physics.objects.vehicles.insert(e, made);
            VehicleState::LIVE
        }
        Err((status, error)) => {
            if registry.get::<VehicleState>(e).map(|s| s.status) != Some(status) {
                log::warn!("luna.physics: vehicle {e:?} cannot be made: {error}");
            }
            physics.objects.vehicle_sync.waiting.insert(e, status);
            status
        }
    };
    match registry.get::<VehicleState>(e).map(|s| s.status) {
        Some(s) if s == status => {}
        Some(_) => registry.get_mut::<VehicleState>(e).unwrap().status = status,
        None => {
            registry.insert(
                e,
                (VehicleState {
                    status,
                    ..Default::default()
                },),
            );
        }
    }
}

/// Makes the vehicle of chassis `e` and adds it to the world, or says why it cannot.
fn make(
    registry: &Registry,
    physics: &mut Physics,
    e: Entity,
    v: &Vehicle,
) -> Result<VehicleObject, (u32, String)> {
    let id = crate::entity_body(registry, e)
        .ok()
        .filter(|&id| physics.world.body(id).is_some())
        .ok_or((VehicleState::DETACHED, "the chassis has no body".into()))?;
    let body = physics.world.body(id).unwrap();
    if !body.is_dynamic() {
        return Err((
            VehicleState::INVALID,
            "the chassis body is not dynamic".into(),
        ));
    }
    let built = build(registry, e, v, body).map_err(|m| (VehicleState::INVALID, m))?;
    let mut c = VehicleConstraint::new(body, &built.settings);
    c.set_vehicle_collision_tester(built.tester);
    let (cid, listener) = physics.world.add_vehicle_constraint(c);
    let seq = physics
        .objects
        .vehicles
        .values()
        .map(|v| v.seq + 1)
        .max()
        .unwrap_or(0);
    Ok(VehicleObject {
        id: cid,
        listener,
        seq,
        input: VehicleInput::default(),
        body: id,
        wheels: built.wheels,
        awake: true,
    })
}

/// Track ratios for a steering input: turning on the spot without throttle, else slowing the
/// track on the inside of the turn.
fn tank_tracks(forward: f32, right: f32) -> (f32, f32, f32) {
    if right == 0.0 {
        return (forward, 1.0, 1.0);
    }
    if forward == 0.0 {
        return (right.abs(), right.signum(), -right.signum());
    }
    let inside = (1.0 - 2.0 * right.abs()).clamp(-1.0, 1.0);
    if right > 0.0 {
        (forward, 1.0, inside)
    } else {
        (forward, inside, 1.0)
    }
}

fn state(w: &PhysicsWorld, id: ConstraintId) -> VehicleState {
    let v = w
        .constraint_as::<VehicleConstraint>(id)
        .expect("vehicles stay in the world");
    let (rpm, gear) = if let Some(c) = v.controller_as::<MotorcycleController>() {
        (c.engine().current_rpm(), c.transmission().current_gear())
    } else if let Some(c) = v.controller_as::<WheeledVehicleController>() {
        (c.engine().current_rpm(), c.transmission().current_gear())
    } else if let Some(c) = v.controller_as::<TrackedVehicleController>() {
        (c.engine().current_rpm(), c.transmission().current_gear())
    } else {
        (0.0, 0)
    };
    let speed = w.body(v.vehicle_body()).map_or(0.0, |b| {
        b.linear_velocity().dot(b.rotation() * v.local_forward())
    });
    VehicleState {
        engine_rpm: rpm,
        gear,
        speed,
        wheels_in_contact: v.wheels().iter().filter(|w| w.has_contact()).count() as u32,
        status: VehicleState::LIVE,
    }
}

/// Writes `VehicleState`, and each wheel's `Transform` and `WheelState`, of the vehicles whose
/// chassis is awake or was awake at the last sync-out; only values that changed are written.
pub(crate) fn sync_out(registry: &mut Registry, physics: &mut Physics) {
    let pw = &physics.world;
    for (&e, v) in &mut physics.objects.vehicles {
        let active = pw.body(v.body).is_some_and(|b| b.is_active());
        if !(active || v.awake) {
            continue;
        }
        v.awake = active;
        let s = state(pw, v.id);
        if registry.get::<VehicleState>(e).is_some_and(|old| *old != s) {
            *registry.get_mut::<VehicleState>(e).unwrap() = s;
        }
        let c = pw
            .constraint_as::<VehicleConstraint>(v.id)
            .expect("vehicles stay in the world");
        for (i, &w) in v.wheels.iter().enumerate() {
            let pose = c.wheel_local_transform(i, Vec3A::Y, Vec3A::X);
            let (_, rotation, translation) = pose.to_scale_rotation_translation();
            let (translation, rotation) = (translation.to_array(), rotation.to_array());
            if registry
                .get::<Transform>(w)
                .is_some_and(|t| t.translation != translation || t.rotation != rotation)
            {
                let t = registry.get_mut::<Transform>(w).unwrap();
                (t.translation, t.rotation) = (translation, rotation);
            }
            let wheel = c.wheel(i);
            let ws = WheelState {
                contact_entity: pw
                    .body(wheel.contact_body_id())
                    .filter(|_| wheel.has_contact())
                    .and_then(|b| Entity::from_bits(b.user_data())),
                suspension_length: wheel.suspension_length(),
                angular_velocity: wheel.angular_velocity(),
                rotation_angle: wheel.rotation_angle(),
                steer_angle: wheel.steer_angle(),
                contact: wheel.has_contact(),
            };
            match registry.get::<WheelState>(w) {
                Some(old) if *old == ws => {}
                Some(_) => *registry.get_mut::<WheelState>(w).unwrap() = ws,
                None if registry.contains(w) => {
                    registry.insert(w, (ws,));
                }
                None => {}
            }
        }
    }
}

/// The simulation, holding the vehicle of `entity`.
fn object(registry: &Registry, entity: Entity) -> Result<luna_app::SlotRef<Physics>, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    if !physics.objects.vehicles.contains_key(&entity) {
        return Err(format!("entity {} is not a vehicle", entity.to_bits()));
    }
    Ok(physics)
}

/// Sets the driver input (see `VehicleInput`); takes effect at once.
pub fn drive_vehicle(
    registry: &mut Registry,
    entity: Entity,
    input: VehicleInput,
) -> Result<(), String> {
    object(registry, entity)?;
    let ok = |x: f32, lo: f32| x.is_finite() && (lo..=1.0).contains(&x);
    if !(ok(input.forward, -1.0)
        && ok(input.right, -1.0)
        && ok(input.brake, 0.0)
        && ok(input.hand_brake, 0.0))
    {
        return Err("forward and right must be in -1..=1, brake and hand_brake in 0..=1".into());
    }
    *registry.get_mut::<VehicleInput>(entity).unwrap() = input;
    crate::sync_in(registry);
    Ok(())
}

/// One wheel as drawn: world position and rotation (the wheel's axle along local Y), radius
/// and width, and whether it touches the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelPose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub radius: f32,
    pub width: f32,
    pub contact: bool,
}

/// The wheels of a vehicle in world space.
pub fn vehicle_wheels(registry: &Registry, entity: Entity) -> Result<Vec<WheelPose>, String> {
    let physics = object(registry, entity)?;
    let o = &physics.objects.vehicles[&entity];
    let v = physics
        .world
        .constraint_as::<VehicleConstraint>(o.id)
        .unwrap();
    let body = physics
        .world
        .body(v.vehicle_body())
        .ok_or("the vehicle has no body")?;
    Ok((0..v.wheels().len())
        .map(|i| {
            let m = v.wheel_world_transform(body, i, Vec3A::Y, Vec3A::X);
            let (_, rotation, translation) = m.to_scale_rotation_translation();
            let w = v.wheel(i);
            WheelPose {
                position: translation.to_array(),
                rotation: rotation.to_array(),
                radius: w.settings().radius,
                width: w.settings().width,
                contact: w.has_contact(),
            }
        })
        .collect())
}

/// A vehicle as JSON: its `VehicleState` and each wheel's `WheelState`.
pub fn vehicle_info(registry: &Registry, entity: Entity) -> Result<Value, String> {
    let physics = object(registry, entity)?;
    let o = &physics.objects.vehicles[&entity];
    let s = state(&physics.world, o.id);
    let v = physics
        .world
        .constraint_as::<VehicleConstraint>(o.id)
        .unwrap();
    let body: BodyId = v.vehicle_body();
    let b = physics.world.body(body).ok_or("the vehicle has no body")?;
    let kind = registry.get::<Vehicle>(entity).map_or(0, |k| k.kind);
    let input = registry
        .get::<VehicleInput>(entity)
        .copied()
        .unwrap_or_default();
    let wheels: Vec<Value> = vehicle_wheels(registry, entity)?
        .iter()
        .zip(v.wheels())
        .zip(&o.wheels)
        .map(|((p, w), e)| {
            json!({
                "entity": e.to_bits(),
                "position": p.position,
                "contact": p.contact,
                "contact_entity": physics.entity(w.contact_body_id()).map_or(0, |e| e.to_bits()),
                "angular_velocity": w.angular_velocity(),
                "suspension_length": w.suspension_length(),
            })
        })
        .collect();
    Ok(json!({
        "entity": entity.to_bits(),
        "kind": VEHICLE_KINDS.get(kind as usize).copied().unwrap_or("car"),
        "position": to_vec3a(b.position()).to_array(),
        "rotation": b.rotation().to_array(),
        "engine_rpm": s.engine_rpm,
        "gear": s.gear,
        "speed": s.speed,
        "wheels_in_contact": s.wheels_in_contact,
        "active": b.is_active(),
        "input": {"forward": input.forward, "right": input.right, "brake": input.brake, "hand_brake": input.hand_brake},
        "wheels": wheels,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_round_trip_and_cut_off_or_unsorted_ones_are_refused() {
        let curves = [
            LinearCurve::new(&[(0.0, 0.8), (0.66, 1.0), (1.0, 0.8)]),
            LinearCurve::new(&[(0.0, 0.0)]),
        ];
        let bytes = curves_bytes(&curves);
        assert_eq!(curves_from_bytes(&bytes).unwrap(), curves);
        assert!(curves_from_bytes(&bytes[..bytes.len() - 2]).is_err());
        assert!(curves_from_bytes(&bytes[..bytes.len() - 4]).is_err());
        let unsorted = curves_bytes(&[LinearCurve::new(&[(1.0, 0.0), (0.5, 1.0)])]);
        assert!(curves_from_bytes(&unsorted).is_err());
    }
}
