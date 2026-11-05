//! Buoyancy and fluid drag on rigid bodies.

use glam::Vec3Swizzles;

use super::Body;
use crate::debug::Color;
use crate::geometry::Plane;
use crate::math::{Affine3A, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::shape::SubmergedVolume;

impl Body {
    /// The part of the body below a fluid surface through `surface_position` with `surface_normal`
    /// (pointing up, out of the fluid). The center of buoyancy is relative to the center of mass.
    pub fn submerged_volume(
        &self,
        surface_position: RVec3,
        surface_normal: Vec3A,
    ) -> SubmergedVolume {
        // The surface is moved next to the body for precision.
        let surface = Plane::from_point_and_normal(
            to_vec3a(surface_position - self.center_of_mass_position()),
            surface_normal,
        );
        self.shape()
            .submerged_volume(&Affine3A::from_quat(self.rotation()), Vec3A::ONE, &surface)
    }

    /// Applies buoyancy and fluid drag for one step of `dt` to a dynamic body below a fluid
    /// surface; see [`apply_buoyancy_impulse_with_volume`](Self::apply_buoyancy_impulse_with_volume).
    /// Returns false (and changes nothing) when the body is not in the fluid. Does not wake the
    /// body.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_buoyancy_impulse(
        &mut self,
        surface_position: RVec3,
        surface_normal: Vec3A,
        buoyancy: f32,
        linear_drag: f32,
        angular_drag: f32,
        fluid_velocity: Vec3A,
        gravity: Vec3A,
        dt: f32,
    ) -> bool {
        let volume = self.submerged_volume(surface_position, surface_normal);
        self.apply_buoyancy_impulse_with_volume(
            &volume,
            buoyancy,
            linear_drag,
            angular_drag,
            fluid_velocity,
            gravity,
            dt,
        )
    }

    /// Applies buoyancy and fluid drag for one step of `dt` from a precomputed submerged volume
    /// (center of buoyancy relative to the center of mass). `buoyancy` 1 is neutral, below 1 the
    /// body sinks and above 1 it floats; `linear_drag` (about 0.5) and `angular_drag` (about 0.01)
    /// slow the body relative to `fluid_velocity`. Returns false when nothing is submerged.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_buoyancy_impulse_with_volume(
        &mut self,
        volume: &SubmergedVolume,
        buoyancy: f32,
        linear_drag: f32,
        angular_drag: f32,
        fluid_velocity: Vec3A,
        gravity: Vec3A,
        dt: f32,
    ) -> bool {
        debug_assert!(!self.is_soft_body(), "buoyancy works on rigid bodies only");
        if volume.submerged_volume <= 0.0 {
            return false;
        }
        let center = volume.center_of_buoyancy;
        crate::debug::query_draw(crate::shape::draws_submerged_volumes, |r, base| {
            let at = base + to_rvec3(center);
            r.draw_marker(at, Color::WHITE, 2.0);
            let text = format!(
                "{:.3} / {:.3}",
                volume.submerged_volume, volume.total_volume
            );
            r.draw_text_3d(at, &text, Color::WHITE, 0.5);
        });
        let rotation = self.rotation();
        let size = self.shape().local_bounds().size();
        let inv_inertia = self.inverse_inertia();
        let mp = self
            .motion_properties_mut()
            .expect("dynamic bodies have motion properties");

        // Buoyancy 1 means the fluid is as dense as the body.
        let inverse_mass = mp.inverse_mass();
        let fluid_density = buoyancy / (volume.total_volume * inverse_mass);
        // Archimedes, applied at the center of buoyancy.
        let buoyancy_impulse =
            -fluid_density * volume.submerged_volume * mp.gravity_factor() * gravity * dt;

        // Quadratic drag on the velocity of the center of buoyancy relative to the fluid, over the
        // area of the local bounding box facing that velocity.
        let linear_velocity = mp.linear_velocity();
        let angular_velocity = mp.angular_velocity();
        let relative_velocity = fluid_velocity - (linear_velocity + angular_velocity.cross(center));
        let relative_speed_sq = relative_velocity.length_squared();
        let area = if relative_speed_sq > 1.0e-12 {
            let local = rotation.inverse() * relative_velocity;
            local.abs().dot(size.yzx() * size.zxy()) / relative_speed_sq.sqrt()
        } else {
            0.0
        };
        let mut drag_impulse = (0.5 * fluid_density * linear_drag * area * dt)
            * relative_velocity
            * relative_velocity.length();
        // Drag never more than stops the body.
        let speed_sq = linear_velocity.length_squared();
        let drag_dv_sq = (drag_impulse * inverse_mass).length_squared();
        if drag_dv_sq > speed_sq {
            drag_impulse *= (speed_sq / drag_dv_sq).sqrt();
        }
        mp.set_linear_velocity(linear_velocity + (drag_impulse + buoyancy_impulse) * inverse_mass);

        // Angular drag scales with the submerged fraction and the average width squared.
        let width = (size.x + size.y + size.z) / 3.0;
        let drag_angular_impulse =
            (-angular_drag * volume.submerged_volume / volume.total_volume * dt * width * width
                / inverse_mass)
                * angular_velocity;
        let mut drag_dw = inv_inertia * drag_angular_impulse;
        let angular_speed_sq = angular_velocity.length_squared();
        let drag_dw_sq = drag_dw.length_squared();
        if drag_dw_sq > angular_speed_sq {
            drag_dw *= (angular_speed_sq / drag_dw_sq).sqrt();
        }
        let dw = drag_dw + inv_inertia * center.cross(buoyancy_impulse + drag_impulse);
        mp.set_angular_velocity(angular_velocity + dw);
        true
    }
}

#[cfg(test)]
mod tests;
