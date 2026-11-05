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

    /// The principal axes (columns of a rotation, right handed) and moments of inertia, largest
    /// moment first, so `inertia = R diag(d) R^T`. `None` when the Jacobi iteration does not
    /// converge.
    pub fn decompose_principal_moments_of_inertia(&self) -> Option<(Mat3A, Vec3A)> {
        let (vectors, values) = eigen_symmetric(&self.inertia)?;
        let mut order = [0, 1, 2];
        order.sort_by(|&a, &b| values[b].total_cmp(&values[a]));
        let mut rotation = Mat3A::from_cols(
            vectors.col(order[0]),
            vectors.col(order[1]),
            vectors.col(order[2]),
        );
        if rotation.x_axis.cross(rotation.y_axis).dot(rotation.z_axis) < 0.0 {
            rotation.z_axis = -rotation.z_axis;
        }
        Some((
            rotation,
            Vec3A::new(values[order[0]], values[order[1]], values[order[2]]),
        ))
    }
}

/// Eigenvectors (columns) and eigenvalues of a symmetric 3x3 matrix by Jacobi rotations.
// Index loops read like the textbook algorithm they follow.
#[allow(clippy::needless_range_loop)]
fn eigen_symmetric(m: &Mat3A) -> Option<(Mat3A, [f32; 3])> {
    const N: usize = 3;
    // a[row][col]
    let mut a = [[0.0f32; N]; N];
    for (c, col) in [m.x_axis, m.y_axis, m.z_axis].iter().enumerate() {
        for r in 0..N {
            a[r][c] = col[r];
        }
    }
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0f32]];
    let mut d = [a[0][0], a[1][1], a[2][2]];
    let mut b = d;
    let mut z = [0.0f32; N];
    for sweep in 0..50 {
        let mut sm = 0.0;
        for ip in 0..N - 1 {
            for iq in ip + 1..N {
                sm += a[ip][iq].abs();
            }
        }
        let avg_sm = sm / (N * N) as f32;
        // Converged (an average off diagonal element that is denormal counts as zero).
        if avg_sm < f32::MIN_POSITIVE {
            let col = |c: usize| Vec3A::new(v[0][c], v[1][c], v[2][c]);
            return Some((Mat3A::from_cols(col(0), col(1), col(2)), d));
        }
        let thresh = if sweep < 4 {
            0.2 * avg_sm
        } else {
            f32::MIN_POSITIVE
        };
        for ip in 0..N - 1 {
            for iq in ip + 1..N {
                let a_pq = a[ip][iq];
                let abs_a_pq = a_pq.abs();
                let g = 100.0 * abs_a_pq;
                if sweep > 4 && d[ip].abs() + g == d[ip].abs() && d[iq].abs() + g == d[iq].abs() {
                    a[ip][iq] = 0.0;
                } else if abs_a_pq > thresh {
                    let h = d[iq] - d[ip];
                    let t = if h.abs() + g == h.abs() {
                        a_pq / h
                    } else {
                        // An infinite theta gives t = 0, which is fine.
                        let theta = 0.5 * h / a_pq;
                        let t = 1.0 / (theta.abs() + (1.0 + theta * theta).sqrt());
                        if theta < 0.0 { -t } else { t }
                    };
                    let c = 1.0 / (1.0 + t * t).sqrt();
                    let s = t * c;
                    let tau = s / (1.0 + c);
                    let h = t * a_pq;
                    a[ip][iq] = 0.0;
                    z[ip] -= h;
                    z[iq] += h;
                    d[ip] -= h;
                    d[iq] += h;
                    let rotate = |m: &mut [[f32; N]; N], i: usize, j: usize, k: usize, l: usize| {
                        let (g, h) = (m[i][j], m[k][l]);
                        m[i][j] = g - s * (h + g * tau);
                        m[k][l] = h + s * (g - h * tau);
                    };
                    for j in 0..ip {
                        rotate(&mut a, j, ip, j, iq);
                    }
                    for j in ip + 1..iq {
                        rotate(&mut a, ip, j, j, iq);
                    }
                    for j in iq + 1..N {
                        rotate(&mut a, ip, j, iq, j);
                    }
                    for j in 0..N {
                        rotate(&mut v, j, ip, j, iq);
                    }
                }
            }
        }
        for ip in 0..N {
            b[ip] += z[ip];
            d[ip] = b[ip];
            z[ip] = 0.0;
        }
    }
    None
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
    #[test]
    fn principal_moments_are_sorted_largest_first_with_a_right_handed_rotation() {
        let m = MassProperties {
            mass: 1.0,
            inertia: Mat3A::from_diagonal(glam::Vec3::new(1.0, 3.0, 2.0)),
        };
        let (r, d) = m.decompose_principal_moments_of_inertia().unwrap();
        assert!(d.abs_diff_eq(Vec3A::new(3.0, 2.0, 1.0), 1.0e-6));
        assert!(r.determinant() > 0.0);
        let back = r * Mat3A::from_diagonal(d.into()) * r.transpose();
        assert!(back.abs_diff_eq(m.inertia, 1.0e-5));

        // A rotated box gives back its own moments.
        let mut m = MassProperties::solid_box(Vec3A::new(1.0, 2.0, 3.0), 1.0);
        let diagonal = Vec3A::new(m.inertia.x_axis.x, m.inertia.y_axis.y, m.inertia.z_axis.z);
        m.rotate(&Mat3A::from_quat(glam::Quat::from_euler(
            glam::EulerRot::XYZ,
            0.3,
            -0.7,
            1.1,
        )));
        let (r, d) = m.decompose_principal_moments_of_inertia().unwrap();
        // The box is longest along Z, so X has the largest moment and Z the smallest.
        assert!(d.abs_diff_eq(diagonal, 1.0e-5));
        let back = r * Mat3A::from_diagonal(d.into()) * r.transpose();
        assert!(back.abs_diff_eq(m.inertia, 1.0e-5));
    }
}
