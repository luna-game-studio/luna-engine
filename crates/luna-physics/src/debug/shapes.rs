//! Drawing shapes: the shape itself, its support function and its supporting faces.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::Arc;

use super::{
    CacheKey, CastShadow, Color, CullMode, DebugRenderer, DebugTriangle, DrawMode, Geometry,
};
use crate::geometry::aabox4::Bounds4;
use crate::geometry::{AABox, AddConvexRadius, ConvexObject};
use crate::math::{
    Affine3A, Quat, Vec3, Vec3A, Vec4, normalized_perpendicular, to_rvec3, unit_sphere,
};
use crate::shape::scale_helpers::is_inside_out;
use crate::shape::triangle_queries::{TriangleVisitor, WalkTriangles};
use crate::shape::{
    BoxShape, CapsuleShape, ConvexHullShape, CylinderShape, DecoratedShape, EmptyShape,
    HeightFieldShape, MeshShape, OffsetCenterOfMassShape, PlaneShape, RotatedTranslatedShape,
    ScaledShape, Shape, ShapeRef, ShapeSubType, SphereShape, SubShapeId, SubShapeIdCreator,
    SupportFunction, SupportMode, SupportingFace, TaperedCapsuleShape, TaperedCylinderShape,
    TriangleShape,
};

/// Debug color of a shape type, used by [`super::ShapeColor::ShapeTypeColor`].
pub fn shape_type_color(sub_type: ShapeSubType) -> Color {
    use ShapeSubType::*;
    match sub_type {
        Sphere | Box | Triangle | Capsule | TaperedCapsule | Cylinder | ConvexHull
        | TaperedCylinder => Color::GREEN,
        StaticCompound => Color::ORANGE,
        MutableCompound => Color::DARK_ORANGE,
        RotatedTranslated => Color::BLUE,
        Scaled => Color::YELLOW,
        OffsetCenterOfMass => Color::CYAN,
        Mesh => Color::RED,
        HeightField => Color::PURPLE,
        SoftBody => Color::DARK_GREEN,
        Plane => Color::DARK_RED,
        Empty => Color::BLACK,
        _ => Color::GREY,
    }
}

fn scale_matrix(scale: Vec3A) -> Affine3A {
    Affine3A::from_scale(scale.into())
}

fn draw_mode(wireframe: bool) -> DrawMode {
    if wireframe {
        DrawMode::Wireframe
    } else {
        DrawMode::Solid
    }
}

/// Draws `shape` scaled by `scale` and placed by its center of mass transform `com`. With
/// `use_material_colors` the shape's materials give the color instead of `color`; with
/// `triangle_groups` every leaf of a mesh's tree gets a color of its own.
///
/// Primitives use the renderer's standard geometries; convex hulls, meshes, height fields and
/// user shapes draw a batch of their triangles, made once and kept in the renderer's cache while
/// the shape is drawn every frame. Soft bodies draw their current triangles.
#[allow(clippy::too_many_arguments)]
pub fn draw_shape(
    r: &mut dyn DebugRenderer,
    shape: &ShapeRef,
    com: &Affine3A,
    scale: Vec3A,
    color: Color,
    use_material_colors: bool,
    triangle_groups: bool,
    wireframe: bool,
) {
    let s: &dyn Shape = &**shape;
    let mode = draw_mode(wireframe);
    let material_color = || Color::from_array(s.material(Default::default()).debug_color());
    let c = if use_material_colors {
        material_color()
    } else {
        color
    };
    let shadow = CastShadow::On;
    match s.sub_type() {
        ShapeSubType::Sphere => {
            let sphere = s.downcast_ref::<SphereShape>().unwrap();
            let m = *com * Affine3A::from_scale(Vec3::splat(sphere.radius() * scale.x.abs()));
            r.draw_unit_sphere(&m, c, shadow, mode);
        }
        ShapeSubType::Box => {
            let b = s.downcast_ref::<BoxShape>().unwrap();
            r.draw_box_transformed(
                &(*com * scale_matrix(scale.abs())),
                &b.local_bounds(),
                c,
                shadow,
                mode,
            );
        }
        ShapeSubType::Capsule => {
            let cap = s.downcast_ref::<CapsuleShape>().unwrap();
            let m = *com * Affine3A::from_scale(Vec3::splat(scale.x.abs()));
            r.draw_capsule(
                &m,
                cap.half_height_of_cylinder(),
                cap.radius(),
                c,
                shadow,
                mode,
            );
        }
        ShapeSubType::Cylinder => {
            let cyl = s.downcast_ref::<CylinderShape>().unwrap();
            let m = *com * scale_matrix(scale.abs());
            r.draw_cylinder(&m, cyl.half_height(), cyl.radius(), c, shadow, mode);
        }
        ShapeSubType::TaperedCylinder => {
            let t = s.downcast_ref::<TaperedCylinderShape>().unwrap();
            let m = *com * scale_matrix(flip_x_if_inside_out(scale));
            // The cylinder is centered on its center of mass, `half_height` up and down.
            let (top, bottom) = (t.half_height(), -t.half_height());
            let offset = -t.center_of_mass().y;
            let m = m * Affine3A::from_translation(Vec3::new(0.0, offset, 0.0));
            r.draw_tapered_cylinder(
                &m,
                top,
                bottom,
                t.top_radius(),
                t.bottom_radius(),
                c,
                shadow,
                mode,
            );
        }
        ShapeSubType::TaperedCapsule => {
            let t = s.downcast_ref::<TaperedCapsuleShape>().unwrap();
            let key = CacheKey::Shape(
                Arc::as_ptr(shape) as *const () as usize,
                TriangleColors::White,
            );
            let geometry = match r.geometry_cache().get(key) {
                Some(g) => g,
                None => {
                    let convex = s.as_convex().unwrap();
                    let support =
                        convex.support_function(SupportMode::IncludeConvexRadius, Vec3A::ONE);
                    let g = r.create_triangle_geometry_for_convex(&|d| support.support(d));
                    r.geometry_cache()
                        .insert(key, Some(g.clone()), Some(shape.clone()));
                    Some(g)
                }
            };
            let Some(geometry) = geometry else { return };
            let m = *com * scale_matrix(flip_x_if_inside_out(scale));
            let bounds = s.world_space_bounds(com, scale);
            let lod = t.top_radius().max(t.bottom_radius());
            r.draw_geometry(
                &m,
                &bounds,
                lod * lod,
                c,
                &geometry,
                CullMode::CullBackFace,
                shadow,
                mode,
            );
        }
        ShapeSubType::Triangle => {
            let t = s.downcast_ref::<TriangleShape>().unwrap();
            let [mut v1, mut v2, v3] = t
                .vertices()
                .map(|v| to_rvec3(com.transform_point3a(scale * v)));
            if is_inside_out(scale) {
                std::mem::swap(&mut v1, &mut v2);
            }
            if wireframe {
                r.draw_wire_triangle(v1, v2, v3, c);
            } else {
                r.draw_triangle(v1, v2, v3, c, CastShadow::Off);
            }
        }
        ShapeSubType::Plane => {
            let p = s.downcast_ref::<PlaneShape>().unwrap();
            let mut v = plane_vertices(p);
            if is_inside_out(scale) {
                v.swap(0, 3);
                v.swap(1, 2);
            }
            let m = *com * scale_matrix(scale);
            let v = v.map(|p| to_rvec3(m.transform_point3a(p)));
            if wireframe {
                r.draw_wire_triangle(v[0], v[1], v[2], c);
                r.draw_wire_triangle(v[0], v[2], v[3], c);
            } else {
                r.draw_triangle(v[0], v[1], v[2], c, shadow);
                r.draw_triangle(v[0], v[2], v[3], c, shadow);
            }
        }
        ShapeSubType::Empty => {
            let _ = s.downcast_ref::<EmptyShape>();
            r.draw_marker(to_rvec3(com.translation), color, scale.x.abs() * 0.1);
        }
        ShapeSubType::RotatedTranslated => {
            let rt = s.downcast_ref::<RotatedTranslatedShape>().unwrap();
            let m = *com * Affine3A::from_quat(rt.rotation());
            let inner = rt.inner_shape();
            draw_shape(
                r,
                inner,
                &m,
                rt.transform_scale(scale),
                color,
                use_material_colors,
                triangle_groups,
                wireframe,
            );
        }
        ShapeSubType::Scaled => {
            let sc = s.downcast_ref::<ScaledShape>().unwrap();
            draw_shape(
                r,
                sc.inner_shape(),
                com,
                scale * sc.scale(),
                color,
                use_material_colors,
                triangle_groups,
                wireframe,
            );
        }
        ShapeSubType::OffsetCenterOfMass => {
            let o = s.downcast_ref::<OffsetCenterOfMassShape>().unwrap();
            let m = crate::math::pre_translated(com, -scale * o.offset());
            draw_shape(
                r,
                o.inner_shape(),
                &m,
                scale,
                color,
                use_material_colors,
                triangle_groups,
                wireframe,
            );
        }
        ShapeSubType::SoftBody => {
            let mut sink = |t: &[Vec3A; 3], _: &crate::material::MaterialRef| {
                let [a, b, c2] = t.map(to_rvec3);
                if wireframe {
                    r.draw_wire_triangle(a, b, c2, color);
                } else {
                    r.draw_triangle(a, b, c2, color, shadow);
                }
                ControlFlow::Continue(())
            };
            let (_, rotation, translation) = com.to_scale_rotation_translation();
            s.get_triangles(
                &AABox::biggest(),
                translation.into(),
                rotation,
                scale,
                &mut sink,
            );
        }
        _ if s.as_compound().is_some() => {
            for sub in s.as_compound().unwrap().sub_shapes() {
                let m = *com * sub.local_transform_no_scale(scale);
                draw_shape(
                    r,
                    &sub.shape,
                    &m,
                    sub.transform_scale(scale),
                    color,
                    use_material_colors,
                    triangle_groups,
                    wireframe,
                );
            }
        }
        ShapeSubType::Mesh if triangle_groups => {
            draw_triangles(r, shape, com, scale, color, TriangleColors::Groups, mode)
        }
        _ => {
            let colors = if use_material_colors {
                TriangleColors::Materials
            } else {
                TriangleColors::White
            };
            draw_triangles(r, shape, com, scale, color, colors, mode)
        }
    }
}

/// Where the triangles of a cached shape batch get their colors.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum TriangleColors {
    White,
    Materials,
    /// A distinct color per leaf of a mesh's tree.
    Groups,
}

/// Draws the shape's triangles as one cached batch (convex hulls, meshes, height fields, user
/// shapes).
fn draw_triangles(
    r: &mut dyn DebugRenderer,
    shape: &ShapeRef,
    com: &Affine3A,
    scale: Vec3A,
    color: Color,
    colors: TriangleColors,
    mode: DrawMode,
) {
    let key = CacheKey::Shape(Arc::as_ptr(shape) as *const () as usize, colors);
    let geometry = match r.geometry_cache().get(key) {
        Some(g) => g,
        None => {
            let mut triangles = Vec::new();
            if let Some(mesh) = shape.downcast_ref::<MeshShape>()
                && colors == TriangleColors::Groups
            {
                mesh.walk_triangles(
                    SubShapeIdCreator::new(),
                    &mut GroupVisitor {
                        mesh,
                        triangles: &mut triangles,
                        group: None,
                        color: 0,
                    },
                );
            } else {
                let mut sink = |t: &[Vec3A; 3], m: &crate::material::MaterialRef| {
                    let c = if colors == TriangleColors::Materials {
                        Color::from_array(m.debug_color())
                    } else {
                        Color::WHITE
                    };
                    triangles.push(DebugTriangle::new(t[0], t[1], t[2], c));
                    ControlFlow::Continue(())
                };
                shape.get_triangles(
                    &AABox::biggest(),
                    Vec3A::ZERO,
                    Quat::IDENTITY,
                    Vec3A::ONE,
                    &mut sink,
                );
            }
            let g = (!triangles.is_empty()).then(|| {
                let batch = r.create_triangle_batch(&triangles);
                Arc::new(Geometry::from_batch(batch, shape.local_bounds()))
            });
            r.geometry_cache()
                .insert(key, g.clone(), Some(shape.clone()));
            g
        }
    };
    let Some(geometry) = geometry else { return };
    let cull = if is_inside_out(scale) {
        CullMode::CullFrontFace
    } else {
        CullMode::CullBackFace
    };
    let m = *com * scale_matrix(scale);
    let c = if colors == TriangleColors::Materials {
        Color::WHITE
    } else {
        color
    };
    r.draw_geometry_placed(&m, c, &geometry, cull, CastShadow::On, mode);
}

/// Collects a mesh's triangles, the next distinct color whenever the walk enters another leaf.
struct GroupVisitor<'a> {
    mesh: &'a MeshShape,
    triangles: &'a mut Vec<DebugTriangle>,
    group: Option<usize>,
    color: u32,
}

impl TriangleVisitor for GroupVisitor<'_> {
    fn test_bounds(&self, _: &Bounds4) -> Vec4 {
        Vec4::ZERO
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], _: u8, id: SubShapeId) {
        let group = self.mesh.leaf_of(id);
        if self.group.is_some_and(|g| g != group) {
            self.color += 1;
        }
        self.group = Some(group);
        let c = Color::distinct(self.color);
        self.triangles.push(DebugTriangle::new(v0, v1, v2, c));
    }
    fn should_abort(&self) -> bool {
        false
    }
}

fn flip_x_if_inside_out(scale: Vec3A) -> Vec3A {
    if is_inside_out(scale) {
        scale * Vec3A::new(-1.0, 1.0, 1.0)
    } else {
        scale
    }
}

/// The 4 corners of a plane shape's square, counter clockwise seen from the front.
fn plane_vertices(p: &PlaneShape) -> [Vec3A; 4] {
    let normal = p.plane().normal();
    let mut perp1 = normalized_perpendicular(normal);
    let perp2 = normal.cross(perp1).normalize();
    perp1 = perp2.cross(normal);
    let (perp1, perp2) = (perp1 * p.half_extent(), perp2 * p.half_extent());
    let point = -normal * p.plane().constant();
    [
        point + perp1 + perp2,
        point + perp1 - perp2,
        point - perp1 - perp2,
        point - perp1 + perp2,
    ]
}

/// Calls `leaf` for every convex leaf of `shape` with its center of mass transform and scale.
fn for_each_convex(
    shape: &dyn Shape,
    com: &Affine3A,
    scale: Vec3A,
    leaf: &mut dyn FnMut(&dyn Shape, &Affine3A, Vec3A),
) {
    for_each_leaf(shape, com, scale, &mut |s, m, sc| {
        if s.as_convex().is_some() {
            leaf(s, m, sc);
        }
    });
}

/// Calls `leaf` for every shape in `shape` that is neither decorated nor a compound, with its
/// center of mass transform and scale.
fn for_each_leaf(
    shape: &dyn Shape,
    com: &Affine3A,
    scale: Vec3A,
    leaf: &mut dyn FnMut(&dyn Shape, &Affine3A, Vec3A),
) {
    if let Some(rt) = shape.downcast_ref::<RotatedTranslatedShape>() {
        let m = *com * Affine3A::from_quat(rt.rotation());
        for_each_leaf(&**rt.inner_shape(), &m, rt.transform_scale(scale), leaf);
    } else if let Some(sc) = shape.downcast_ref::<ScaledShape>() {
        for_each_leaf(&**sc.inner_shape(), com, scale * sc.scale(), leaf);
    } else if let Some(o) = shape.downcast_ref::<OffsetCenterOfMassShape>() {
        let m = crate::math::pre_translated(com, -scale * o.offset());
        for_each_leaf(&**o.inner_shape(), &m, scale, leaf);
    } else if let Some(c) = shape.as_compound() {
        for sub in c.sub_shapes() {
            let m = *com * sub.local_transform_no_scale(scale);
            for_each_leaf(&*sub.shape, &m, sub.transform_scale(scale), leaf);
        }
    } else {
        leaf(shape, com, scale);
    }
}

/// Draws the edges of every triangle a mesh or height field walk visits: active edges as green
/// arrows, the others grey.
struct OutlineVisitor<'a> {
    r: &'a mut dyn DebugRenderer,
    m: Affine3A,
}

impl TriangleVisitor for OutlineVisitor<'_> {
    fn test_bounds(&self, _: &Bounds4) -> Vec4 {
        Vec4::ZERO
    }

    fn visit_triangle(&mut self, v: [Vec3A; 3], active_edges: u8, _: SubShapeId) {
        let v = v.map(|p| to_rvec3(self.m.transform_point3a(p)));
        for i in 0..3 {
            let (a, b) = (v[i], v[(i + 1) % 3]);
            if active_edges & (1 << i) != 0 {
                self.r.draw_arrow(a, b, Color::GREEN, 0.01);
            } else {
                self.r.draw_line(a, b, Color::GREY);
            }
        }
    }

    fn should_abort(&self) -> bool {
        false
    }
}

/// The outlines drawn on top of a shape: with `triangles` the triangles of its meshes and
/// height fields (active edges as green arrows, the others grey), with `faces` the faces of its
/// convex hulls (grey).
pub(crate) fn draw_shape_outlines(
    r: &mut dyn DebugRenderer,
    shape: &dyn Shape,
    com: &Affine3A,
    scale: Vec3A,
    triangles: bool,
    faces: bool,
) {
    for_each_leaf(shape, com, scale, &mut |s, com, scale| {
        let m = *com * scale_matrix(scale);
        if triangles {
            let mut visitor = OutlineVisitor { r: &mut *r, m };
            if let Some(mesh) = s.downcast_ref::<MeshShape>() {
                mesh.walk_triangles(SubShapeIdCreator::new(), &mut visitor);
            } else if let Some(hf) = s.downcast_ref::<HeightFieldShape>() {
                hf.walk_triangles(SubShapeIdCreator::new(), &mut visitor);
            }
        }
        if faces && let Some(hull) = s.downcast_ref::<ConvexHullShape>() {
            for face in 0..hull.num_faces() {
                let v: Vec<_> = hull
                    .face_vertices(face)
                    .map(|i| to_rvec3(m.transform_point3a(hull.point(i))))
                    .collect();
                for i in 0..v.len() {
                    r.draw_line(v[(i + v.len() - 1) % v.len()], v[i], Color::GREY);
                }
            }
        }
    });
}

/// Draws the support function of every convex leaf (convex radius included) as a convex
/// geometry; with `draw_support_direction` also an arrow per sampled direction at the point it
/// maps to.
pub fn draw_shape_get_support_function(
    r: &mut dyn DebugRenderer,
    shape: &dyn Shape,
    com: &Affine3A,
    scale: Vec3A,
    color: Color,
    draw_support_direction: bool,
) {
    for_each_convex(shape, com, scale, &mut |leaf, com, scale| {
        let convex = leaf.as_convex().unwrap();
        let support = convex.support_function(SupportMode::ExcludeConvexRadius, scale);
        let add = AddConvexRadius::new(&support, support.convex_radius());
        let geometry = r.create_triangle_geometry_for_convex(&|d| add.support(d));
        let bounds = geometry.bounds.transformed(com);
        let lod_scale_sq = geometry.bounds.extent().length_squared();
        r.draw_geometry(
            com,
            &bounds,
            lod_scale_sq,
            color,
            &geometry,
            CullMode::CullBackFace,
            CastShadow::On,
            DrawMode::Solid,
        );
        if draw_support_direction {
            for &v in unit_sphere() {
                let direction = 0.05 * v;
                let pos = add.support(direction);
                let from = to_rvec3(com.transform_point3a(pos));
                let to = to_rvec3(com.transform_point3a(pos + direction));
                r.draw_marker(from, Color::WHITE, 0.001);
                r.draw_arrow(from, to, Color::WHITE, 0.001);
            }
        }
    });
}

/// Draws the supporting faces of every convex leaf: each distinct face found for the sampled
/// directions in its own color, with its normal and the directions that found it.
pub fn draw_shape_get_supporting_face(
    r: &mut dyn DebugRenderer,
    shape: &dyn Shape,
    com: &Affine3A,
    scale: Vec3A,
) {
    for_each_convex(shape, com, scale, &mut |leaf, com, scale| {
        // Faces in the order first found, with the directions that found them.
        let mut faces: Vec<(Vec<Vec3A>, Vec<Vec3A>)> = Vec::new();
        let mut index: HashMap<Vec<[u32; 3]>, usize> = HashMap::new();
        for &v in unit_sphere() {
            let direction = 0.05 * v;
            let mut face = SupportingFace::new();
            leaf.supporting_face(
                Default::default(),
                direction,
                scale,
                &Affine3A::IDENTITY,
                &mut face,
            );
            if face.is_empty() {
                continue;
            }
            let points: Vec<Vec3A> = face.iter().copied().collect();
            let key = points
                .iter()
                .map(|p| p.to_array().map(f32::to_bits))
                .collect();
            let i = *index.entry(key).or_insert_with(|| {
                faces.push((points, Vec::new()));
                faces.len() - 1
            });
            faces[i].1.push(direction);
        }
        let origin = Affine3A::from_translation(com.translation.into());
        for (k, (mut face, directions)) in faces.into_iter().enumerate() {
            let color = Color::distinct(k as u32);
            let normal = if face.len() >= 3 {
                (face[2] - face[1])
                    .cross(face[0] - face[1])
                    .try_normalize()
                    .unwrap_or(Vec3A::ZERO)
            } else {
                Vec3A::ZERO
            };
            // Moved forward a little so the face is visible on the shape.
            let displacement = 0.001 * normal;
            let mut center = Vec3A::ZERO;
            for v in &mut face {
                *v = com.matrix3 * (*v + displacement);
                center += *v;
            }
            let center = to_rvec3(com.translation + center / face.len() as f32);
            let arrow = if face.len() >= 3 { 0.001 } else { 0.0 };
            r.draw_wire_polygon(&origin, &face, color, arrow);
            if face.len() >= 3 {
                r.draw_arrow(center, center + to_rvec3(com.matrix3 * normal), color, 0.01);
            }
            for d in directions {
                r.draw_arrow(center, center + to_rvec3(com.matrix3 * -d), color, 0.001);
            }
        }
    });
}
