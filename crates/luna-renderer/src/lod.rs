use glam::{Mat4, Vec3, Vec4};

/// The screen-space error test the cluster cull shader runs, on the CPU.
///
/// An error `e` at a LOD sphere `(c, r)` is seen from the sphere's closest point:
/// `e * proj_scale / max(dist(eye, c) - r, near)` pixels, with
/// `proj_scale = viewport_height / (2 * tan(fov_y / 2))`. Instance scale multiplies `e` and `r`.
/// Use it with `luna_vgeo::select_cut` to get the cut the GPU draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodProjection {
    pub eye: Vec3,
    /// Pixels covered by one world unit at distance 1.
    pub proj_scale: f32,
    pub near: f32,
    /// Largest imperceptible error, in pixels.
    pub threshold_px: f32,
}

impl LodProjection {
    pub fn new(eye: Vec3, fov_y: f32, viewport_height: u32, near: f32, threshold_px: f32) -> Self {
        LodProjection {
            eye,
            proj_scale: viewport_height as f32 / (2.0 * (fov_y * 0.5).tan()),
            near,
            threshold_px,
        }
    }

    /// Whether `error` at the mesh-space `sphere` (`[x, y, z, radius]`) of an instance projects to
    /// at most the threshold. Written exactly as the shader evaluates it.
    pub fn imperceptible(
        &self,
        world_from_local: &Mat4,
        max_scale: f32,
        sphere: [f32; 4],
        error: f32,
    ) -> bool {
        let center = world_from_local.transform_point3(Vec3::new(sphere[0], sphere[1], sphere[2]));
        let d = (self.eye.distance(center) - sphere[3] * max_scale).max(self.near);
        error * max_scale * self.proj_scale <= self.threshold_px * d
    }
}

/// Left, right, bottom, top and near planes of a reverse-Z infinite projection, normals pointing
/// inside: a point is inside when `dot(n, p) + w >= 0`.
pub(crate) fn frustum_planes(clip_from_world: &Mat4) -> [Vec4; 5] {
    let m = clip_from_world.transpose();
    let (x, y, z, w) = (m.x_axis, m.y_axis, m.z_axis, m.w_axis);
    [w + x, w - x, w + y, w - y, w - z].map(|p| p / p.truncate().length())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shaders' frustum test.
    fn sphere_outside(planes: &[Vec4; 5], center: Vec3, radius: f32) -> bool {
        planes
            .iter()
            .any(|p| p.truncate().dot(center) + p.w < -radius)
    }

    #[test]
    fn frustum_keeps_spheres_in_front_and_rejects_those_behind_or_beside() {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
        let planes = frustum_planes(&proj);
        assert!(!sphere_outside(&planes, Vec3::new(0.0, 0.0, -10.0), 1.0));
        assert!(sphere_outside(&planes, Vec3::new(0.0, 0.0, 10.0), 1.0));
        assert!(sphere_outside(&planes, Vec3::new(100.0, 0.0, -10.0), 1.0));
        assert!(!sphere_outside(&planes, Vec3::new(1e6, 0.0, -1e7), 1.0));
    }

    #[test]
    fn errors_project_to_pixels_shrinking_with_distance_and_growing_with_scale() {
        // fov 90 degrees, 200 px high: proj_scale = 100 px per unit at distance 1.
        let lod = LodProjection::new(Vec3::ZERO, std::f32::consts::FRAC_PI_2, 200, 0.1, 1.0);
        let at = |z: f32| [0.0, 0.0, -z, 0.0];
        assert!(lod.imperceptible(&Mat4::IDENTITY, 1.0, at(1.0), 0.009));
        assert!(!lod.imperceptible(&Mat4::IDENTITY, 1.0, at(1.0), 0.011));
        assert!(lod.imperceptible(&Mat4::IDENTITY, 1.0, at(2.0), 0.019));
        // Scaled instances project scaled errors.
        assert!(!lod.imperceptible(&Mat4::IDENTITY, 2.0, at(2.0), 0.019));
        assert!(!lod.imperceptible(&Mat4::IDENTITY, 1.0, at(1.0), f32::MAX));
    }
}
