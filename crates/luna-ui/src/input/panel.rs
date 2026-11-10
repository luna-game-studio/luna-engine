//! World panels: UI roots shown on quads in the scene. The pointer reaches one by the ray from
//! the main camera through it.

use glam::Vec3;
use luna_ecs::{Entity, Registry, component};

use crate::*;

component! {
    /// Shows UI root `root` on this entity's quad and routes the pointer to it. The quad is
    /// `size` (local units) centred on the entity's origin in its local XY plane, +Y up: the
    /// root's top-left corner is at local `(-size.x / 2, size.y / 2)`, its bottom-right at
    /// `(size.x / 2, -size.y / 2)`, so a quad mesh with texture coordinates (0, 0) at the top
    /// left whose material samples the root's target texture shows the root as it is routed.
    /// The pose is the entity's `luna-scene` one; the root is normally an offscreen root.
    pub struct UiWorldPanel {
        pub root: Option<Entity>,
        pub size: [f32; 2],
    }
}

/// The ray from the main camera through physical pixel `px` of the screen.
fn ray(registry: &mut Registry, px: [f32; 2]) -> Option<(Vec3, Vec3)> {
    let screen = screen_root(registry)?;
    let r = *registry.get::<UiRoot>(screen)?;
    let size = [r.size[0] * r.scale, r.size[1] * r.scale].map(|s| s.round() as u32);
    let (origin, dir) = luna_renderer::camera_ray(registry, px, size)?;
    Some((Vec3::from(origin), Vec3::from(dir)))
}

/// Where `ray` meets the plane of panel `e`: the distance along it, the point in the root's
/// units, and whether it lies on the quad. `None` when it misses the plane.
fn meet(
    registry: &Registry,
    e: Entity,
    p: &UiWorldPanel,
    (o, d): (Vec3, Vec3),
) -> Option<(f32, [f32; 2], bool)> {
    let root = registry.get::<UiRoot>(p.root?)?;
    let local = luna_scene::render_pose(registry, e)?.affine().inverse();
    let (o, d) = (local.transform_point3(o), local.transform_vector3(d));
    // The distance along a line keeps its parameter under an affine map.
    let t = -o.z / d.z;
    if !t.is_finite() || t <= 0.0 {
        return None;
    }
    let q = o + d * t;
    let u = q.x / p.size[0] + 0.5;
    let v = 0.5 - q.y / p.size[1];
    let on = (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v);
    Some((t, [u * root.size[0], v * root.size[1]], on))
}

/// The node under physical pixel `px` on the nearest world panel the ray from the camera meets
/// on its quad (a panel covers the panels behind it, nodes or not).
pub(crate) fn find(registry: &mut Registry, px: [f32; 2]) -> Option<Entity> {
    let ray = ray(registry, px)?;
    let mut nearest: Option<(f32, Entity, [f32; 2])> = None;
    for (e, p) in all::<UiWorldPanel>(registry) {
        if let (Some((t, at, true)), Some(root)) = (meet(registry, e, &p, ray), p.root)
            && nearest.is_none_or(|n| t < n.0)
        {
            nearest = Some((t, root, at));
        }
    }
    let (_, root, at) = nearest?;
    super::hit::find_in(registry, root, at)
}

/// Physical pixel `px` in the units of `root`: through the camera ray for a world panel's root
/// (infinitely far when the ray misses its plane), else by the root's scale.
pub(crate) fn point(registry: &mut Registry, root: Entity, px: [f32; 2]) -> [f32; 2] {
    let panel = all::<UiWorldPanel>(registry)
        .into_iter()
        .find(|(_, p)| p.root == Some(root));
    let Some((e, p)) = panel else {
        let scale = registry.get::<UiRoot>(root).map_or(1.0, |r| r.scale);
        let scale = if scale > 0.0 { scale } else { 1.0 };
        return [px[0] / scale, px[1] / scale];
    };
    ray(registry, px)
        .and_then(|ray| meet(registry, e, &p, ray))
        .map_or([f32::INFINITY; 2], |m| m.1)
}
