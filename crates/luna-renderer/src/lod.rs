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

/// The widest view the camera's vertical field of view holds for.
const WIDEST_ASPECT: f32 = 16.0 / 9.0;

/// The reverse-Z infinite projection of a camera with vertical field of view `fov_y` into a
/// `width` x `height` view, and the vertical field of view it uses. Pixels are square at every
/// aspect. Views wider than 16:9 keep the horizontal field of view 16:9 has (and see less
/// vertically): otherwise the horizontal field of view grows without bound and perspective
/// stretches everything off center sideways.
pub(crate) fn perspective(fov_y: f32, width: u32, height: u32, near: f32) -> (Mat4, f32) {
    let aspect = width as f32 / height as f32;
    let fov_y = if aspect > WIDEST_ASPECT {
        2.0 * ((fov_y * 0.5).tan() * WIDEST_ASPECT / aspect).atan()
    } else {
        fov_y
    };
    let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov_y, aspect, near);
    (proj, fov_y)
}

/// The world-space ray (origin, unit direction) through point `pixel` (pixels from the top
/// left) of a `size` view of the main camera (in entity order, the first `Camera` with nonzero
/// `active` and no `target`, at its `luna-scene` pose), projected as the renderer draws it.
/// `None` without a main camera.
pub fn camera_ray(
    registry: &mut luna_ecs::Registry,
    pixel: [f32; 2],
    size: [u32; 2],
) -> Option<([f32; 3], [f32; 3])> {
    let mut main = None;
    registry
        .query::<(
            luna_ecs::Entity,
            &luna_scene::GlobalTransform,
            &crate::Camera,
        )>()
        .for_each(registry, |(e, t, c)| {
            let first = main.is_none_or(|(m, ..): (luna_ecs::Entity, _, _)| e < m);
            if first && c.active != 0 && c.target.is_none() {
                main = Some((e, *t, *c));
            }
        });
    let (e, pose, camera) = main?;
    let pose = luna_scene::render_pose(registry, e).unwrap_or(pose);
    let (_, rotation, eye) = pose.to_scale_rotation_translation();
    let [w, h] = size.map(|s| s.max(1));
    let (_, fov_y) = perspective(camera.fov_y, w, h, camera.near.max(1e-4));
    let (w, h) = (w as f32, h as f32);
    let tan = (fov_y * 0.5).tan();
    let ndc = [pixel[0] / w * 2.0 - 1.0, 1.0 - pixel[1] / h * 2.0];
    let dir = rotation * Vec3::new(ndc[0] * tan * w / h, ndc[1] * tan, -1.0).normalize();
    Some((eye.to_array(), dir.to_array()))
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

    /// Pixel offset from the view center of the view-space point `p` in a `w` x `h` view.
    fn pixels(proj: &Mat4, p: Vec3, w: u32, h: u32) -> (f32, f32) {
        let c = proj.project_point3(p);
        (c.x * w as f32 / 2.0, c.y * h as f32 / 2.0)
    }

    #[test]
    fn equal_offsets_across_and_up_the_view_cover_equal_pixels_at_every_aspect() {
        for (w, h) in [(1280, 577), (1280, 720), (600, 800), (64, 64), (3000, 400)] {
            let (proj, _) = perspective(1.0, w, h, 0.1);
            let (x, _) = pixels(&proj, Vec3::new(0.3, 0.0, -5.0), w, h);
            let (_, y) = pixels(&proj, Vec3::new(0.0, 0.3, -5.0), w, h);
            assert!(
                (x - y).abs() < 1e-3 * x,
                "{w} x {h}: {x} px across, {y} px up"
            );
        }
    }

    #[test]
    fn views_wider_than_16_by_9_keep_its_horizontal_field_of_view() {
        let half_width = |w, h| {
            let (proj, _) = perspective(1.0, w, h, 0.1);
            // The view-space x at distance 1 that lands on the right edge.
            1.0 / proj.x_axis.x
        };
        let wide = half_width(1280, 577);
        assert!((wide - half_width(1280, 720)).abs() < 1e-5, "{wide}");
        // Up to 16:9 the vertical field of view holds.
        for (w, h) in [(1280, 720), (600, 800), (64, 64)] {
            let (proj, fov_y) = perspective(1.0, w, h, 0.1);
            assert_eq!(fov_y, 1.0);
            assert!((1.0 / proj.y_axis.y - 0.5f32.tan()).abs() < 1e-6);
        }
        let (_, fov_y) = perspective(1.0, 1280, 577, 0.1);
        assert!(fov_y < 1.0);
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
