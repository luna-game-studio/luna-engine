use crate::math::{Mat3A, Vec3A};

/// Mass (kg) and inertia tensor (kg m^2) of a shape or body, about its center of mass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MassProperties {
    pub mass: f32,
    pub inertia: Mat3A,
}

impl Default for MassProperties {
    fn default() -> Self {
        Self {
            mass: 0.0,
            inertia: Mat3A::ZERO,
        }
    }
}

impl MassProperties {
    /// Solid box with edge lengths `box_size` and uniform `density`.
    pub fn solid_box(box_size: Vec3A, density: f32) -> Self {
        let mass = box_size.x * box_size.y * box_size.z * density;
        let sq = box_size * box_size;
        let diag = Vec3A::new(sq.y + sq.z, sq.x + sq.z, sq.x + sq.y) * (mass / 12.0);
        Self {
            mass,
            inertia: Mat3A::from_diagonal(diag.into()),
        }
    }

    /// Sets the mass and scales the inertia along with it (only the mass when it was zero).
    pub fn scale_to_mass(&mut self, mass: f32) {
        if self.mass > 0.0 {
            self.inertia *= mass / self.mass;
        }
        self.mass = mass;
    }

    /// Rotates the inertia tensor: `R I R^T`.
    pub fn rotate(&mut self, rotation: &Mat3A) {
        self.inertia = *rotation * self.inertia * rotation.transpose();
    }

    /// Moves the reference point away from the center of mass (parallel axis theorem).
    pub fn translate(&mut self, translation: Vec3A) {
        let t = translation;
        let outer = Mat3A::from_cols(t * t.x, t * t.y, t * t.z);
        self.inertia += (Mat3A::from_diagonal(glam::Vec3::splat(t.dot(t))) - outer) * self.mass;
    }

    /// Scales the body; negative components mirror it. Mass scales with |volume|.
    pub fn scale(&mut self, scale: Vec3A) {
        let i = &self.inertia;
        let diagonal = Vec3A::new(i.x_axis.x, i.y_axis.y, i.z_axis.z);
        // Isolate sum(m x^2), sum(m y^2), sum(m z^2) from the diagonal.
        let xyz_sq = Vec3A::splat(0.5 * diagonal.element_sum()) - diagonal;
        let s = scale * scale * xyz_sq;
        let i_xy = scale.x * scale.y * i.y_axis.x;
        let i_xz = scale.x * scale.z * i.z_axis.x;
        let i_yz = scale.y * scale.z * i.z_axis.y;
        let mass_scale = (scale.x * scale.y * scale.z).abs();
        self.inertia = Mat3A::from_cols(
            Vec3A::new(s.y + s.z, i_xy, i_xz),
            Vec3A::new(i_xy, s.x + s.z, i_yz),
            Vec3A::new(i_xz, i_yz, s.x + s.y),
        ) * mass_scale;
        self.mass *= mass_scale;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_box_mass_is_volume_times_density() {
        let m = MassProperties::solid_box(Vec3A::new(5.0, 6.0, 7.0), 1.5);
        assert!((m.mass - 5.0 * 6.0 * 7.0 * 1.5).abs() <= 1.0e-6 * m.mass);
        assert!((m.inertia.x_axis.x - m.mass * (36.0 + 49.0) / 12.0).abs() < 1.0e-3);
    }

    #[test]
    fn scaling_a_unit_box_matches_the_scaled_box() {
        let mut m = MassProperties::solid_box(Vec3A::ONE, 2.0);
        m.scale(Vec3A::new(2.0, -3.0, 4.0));
        let expected = MassProperties::solid_box(Vec3A::new(2.0, 3.0, 4.0), 2.0);
        assert!((m.mass - expected.mass).abs() < 1.0e-4);
        assert!(m.inertia.abs_diff_eq(expected.inertia, 1.0e-3));
    }

    #[test]
    fn translating_adds_parallel_axis_term() {
        let mut m = MassProperties::solid_box(Vec3A::ONE, 1.0);
        let before = m.inertia;
        m.translate(Vec3A::new(0.0, 2.0, 0.0));
        assert!((m.inertia.x_axis.x - (before.x_axis.x + 4.0)).abs() < 1.0e-6);
        assert!((m.inertia.y_axis.y - before.y_axis.y).abs() < 1.0e-6);
        assert!((m.inertia.z_axis.z - (before.z_axis.z + 4.0)).abs() < 1.0e-6);
    }
}
