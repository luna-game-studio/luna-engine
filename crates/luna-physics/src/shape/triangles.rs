//! Template triangle lists used to triangulate rounded shapes (vertex triples, counter clockwise from outside).

use std::ops::ControlFlow;
use std::sync::OnceLock;

use crate::material::MaterialRef;
use crate::math::{Affine3A, PI, Vec3A, cos, sin};
use crate::shape::TriangleSink;

fn unit_sphere_helper(out: &mut Vec<Vec3A>, v1: Vec3A, v2: Vec3A, v3: Vec3A, level: u32) {
    let c1 = (v1 + v2).normalize();
    let c2 = (v2 + v3).normalize();
    let c3 = (v3 + v1).normalize();
    if level > 0 {
        unit_sphere_helper(out, v1, c1, c3, level - 1);
        unit_sphere_helper(out, c1, c2, c3, level - 1);
        unit_sphere_helper(out, c1, v2, c2, level - 1);
        unit_sphere_helper(out, c3, c2, v3, level - 1);
    } else {
        out.extend([v1, v2, v3]);
    }
}

/// Upper (+Y) half of a unit sphere subdivided `level` times.
pub fn half_unit_sphere_top(level: u32) -> Vec<Vec3A> {
    let (x, y, z) = (Vec3A::X, Vec3A::Y, Vec3A::Z);
    let mut v = Vec::new();
    unit_sphere_helper(&mut v, x, y, z, level);
    unit_sphere_helper(&mut v, y, -x, z, level);
    unit_sphere_helper(&mut v, y, x, -z, level);
    unit_sphere_helper(&mut v, -x, y, -z, level);
    v
}

/// Lower (-Y) half of a unit sphere subdivided `level` times.
pub fn half_unit_sphere_bottom(level: u32) -> Vec<Vec3A> {
    let (x, y, z) = (Vec3A::X, Vec3A::Y, Vec3A::Z);
    let mut v = Vec::new();
    unit_sphere_helper(&mut v, -x, -y, z, level);
    unit_sphere_helper(&mut v, -y, x, z, level);
    unit_sphere_helper(&mut v, x, -y, -z, level);
    unit_sphere_helper(&mut v, -y, -x, -z, level);
    v
}

/// Level 2 unit sphere (both halves, 128 triangles), the template for spheres and support-sampled shapes.
pub fn unit_sphere() -> &'static [Vec3A] {
    static VERTS: OnceLock<Vec<Vec3A>> = OnceLock::new();
    VERTS.get_or_init(|| {
        let mut v = half_unit_sphere_top(2);
        v.extend(half_unit_sphere_bottom(2));
        v
    })
}

/// Open unit cylinder side from y = 1 down to y = -1 with `4 * 2^level` segments.
pub fn unit_open_cylinder(level: u32) -> Vec<Vec3A> {
    let bottom_offset = Vec3A::new(0.0, -2.0, 0.0);
    let n = 4 * (1 << level);
    let mut v = Vec::with_capacity(n * 6);
    for i in 0..n {
        let a1 = 2.0 * PI * (i as f32 / n as f32);
        let a2 = 2.0 * PI * ((i + 1) as f32 / n as f32);
        let t1 = Vec3A::new(sin(a1), 1.0, cos(a1));
        let t2 = Vec3A::new(sin(a2), 1.0, cos(a2));
        let b1 = t1 + bottom_offset;
        let b2 = t2 + bottom_offset;
        v.extend([t1, b1, t2, t2, b1, b2]);
    }
    v
}

/// Transforms template triangles and sends them to `sink`, flipping winding when inside out.
pub fn emit(
    local_to_world: &Affine3A,
    vertices: &[Vec3A],
    inside_out: bool,
    material: &MaterialRef,
    sink: &mut TriangleSink,
) -> ControlFlow<()> {
    for t in vertices.as_chunks::<3>().0 {
        let p = |v: Vec3A| local_to_world.transform_point3a(v);
        let tri = if inside_out {
            [p(t[0]), p(t[2]), p(t[1])]
        } else {
            [p(t[0]), p(t[1]), p(t[2])]
        };
        sink(&tri, material)?;
    }
    ControlFlow::Continue(())
}
