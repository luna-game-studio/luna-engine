//! The simulation settings as Registry data: [`PhysicsSettings`] on the `luna.physics` singleton,
//! applied to the simulation at each sync-in.

use luna_ecs::{Registry, component};
use luna_physics::math::Vec3A;
use luna_physics::settings::PhysicsSettings as SimSettings;

use crate::{PHYSICS, Physics};

component! {
    /// The simulation settings, on the `luna.physics` singleton: `gravity` (m/s²), `paused` (fixed
    /// steps skip the simulation step; `physics.step` still advances it), `collision_steps` per
    /// fixed step, the solver's `num_velocity_steps` and `num_position_steps`, `baumgarte` (the
    /// part of the position error corrected per iteration), `penetration_slop` and
    /// `speculative_contact_distance` (m), `min_velocity_for_restitution` (m/s) and the sleep
    /// settings `allow_sleeping`, `time_before_sleep` (s) and `point_velocity_sleep_threshold`
    /// (m/s). The step length is `luna-ecs::FixedTime`'s `dt`.
    ///
    /// The module applies a change at the next sync-in (the next fixed step). It reads the values
    /// clamped to their ranges, and leaves the component as written: `collision_steps` 1 to 16,
    /// `num_velocity_steps` 1 to 255, `num_position_steps` 0 to 255, the other numbers at least
    /// 0; a non-finite number reads as its default (0 for a gravity component). A missing
    /// component is put back with the running settings.
    pub struct PhysicsSettings {
        pub gravity: [f32; 3],
        pub paused: bool,
        pub collision_steps: u32,
        pub num_velocity_steps: u32,
        pub num_position_steps: u32,
        pub baumgarte: f32,
        pub penetration_slop: f32,
        pub speculative_contact_distance: f32,
        pub min_velocity_for_restitution: f32,
        pub allow_sleeping: bool,
        pub time_before_sleep: f32,
        pub point_velocity_sleep_threshold: f32,
    }
}

impl Default for PhysicsSettings {
    /// Earth gravity, one collision step and Jolt's solver and sleep defaults.
    fn default() -> Self {
        Self::of(&SimSettings::default(), [0.0, -9.81, 0.0], 1, false)
    }
}

impl PhysicsSettings {
    fn of(s: &SimSettings, gravity: [f32; 3], collision_steps: u32, paused: bool) -> Self {
        PhysicsSettings {
            gravity,
            paused,
            collision_steps,
            num_velocity_steps: s.num_velocity_steps,
            num_position_steps: s.num_position_steps,
            baumgarte: s.baumgarte,
            penetration_slop: s.penetration_slop,
            speculative_contact_distance: s.speculative_contact_distance,
            min_velocity_for_restitution: s.min_velocity_for_restitution,
            allow_sleeping: s.allow_sleeping,
            time_before_sleep: s.time_before_sleep,
            point_velocity_sleep_threshold: s.point_velocity_sleep_threshold,
        }
    }

    /// The settings `physics` runs with.
    fn running(physics: &Physics) -> Self {
        let w = &physics.world;
        let g = w.gravity().to_array();
        Self::of(w.settings(), g, physics.collision_steps, physics.paused)
    }

    /// These settings with every value in its range.
    fn clamped(&self) -> Self {
        let d = Self::default();
        let positive = |v: f32, default: f32| if v.is_finite() { v.max(0.0) } else { default };
        PhysicsSettings {
            gravity: self.gravity.map(|g| if g.is_finite() { g } else { 0.0 }),
            paused: self.paused,
            collision_steps: self.collision_steps.clamp(1, 16),
            num_velocity_steps: self.num_velocity_steps.clamp(1, 255),
            num_position_steps: self.num_position_steps.min(255),
            baumgarte: positive(self.baumgarte, d.baumgarte),
            penetration_slop: positive(self.penetration_slop, d.penetration_slop),
            speculative_contact_distance: positive(
                self.speculative_contact_distance,
                d.speculative_contact_distance,
            ),
            min_velocity_for_restitution: positive(
                self.min_velocity_for_restitution,
                d.min_velocity_for_restitution,
            ),
            allow_sleeping: self.allow_sleeping,
            time_before_sleep: positive(self.time_before_sleep, d.time_before_sleep),
            point_velocity_sleep_threshold: positive(
                self.point_velocity_sleep_threshold,
                d.point_velocity_sleep_threshold,
            ),
        }
    }

    fn apply(&self, physics: &mut Physics) {
        let c = self.clamped();
        let mut s = *physics.world.settings();
        s.num_velocity_steps = c.num_velocity_steps;
        s.num_position_steps = c.num_position_steps;
        s.baumgarte = c.baumgarte;
        s.penetration_slop = c.penetration_slop;
        s.speculative_contact_distance = c.speculative_contact_distance;
        s.min_velocity_for_restitution = c.min_velocity_for_restitution;
        s.allow_sleeping = c.allow_sleeping;
        s.time_before_sleep = c.time_before_sleep;
        s.point_velocity_sleep_threshold = c.point_velocity_sleep_threshold;
        if s != *physics.world.settings() {
            physics.world.set_settings(s);
        }
        let g = Vec3A::from_array(c.gravity);
        if g != physics.world.gravity() {
            physics.world.set_gravity(g);
        }
        physics.collision_steps = c.collision_steps;
        physics.paused = c.paused;
    }
}

/// Applies the singleton's [`PhysicsSettings`] when they differ from those last applied; a
/// missing component is put back with the running settings.
pub(crate) fn sync(registry: &mut Registry) {
    let Some(single) = registry.find_singleton(PHYSICS) else {
        return;
    };
    let wanted = registry.get::<PhysicsSettings>(single).copied();
    let Some(mut physics) = crate::physics_of_mut(registry) else {
        return;
    };
    match wanted {
        Some(s) if physics.settings == Some(s) => {}
        Some(s) => {
            s.apply(&mut physics);
            physics.settings = Some(s);
        }
        None => {
            let s = PhysicsSettings::running(&physics);
            physics.settings = Some(s);
            drop(physics);
            registry.insert(single, (s,));
        }
    }
}
