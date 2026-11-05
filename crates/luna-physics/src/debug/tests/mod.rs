//! Debug drawing through the public seams: what a world draws into a recording renderer.

mod constraints;
mod states;
mod step;
mod world;

use super::*;
use crate::body::{Activation, MotionQuality, MotionType};
use crate::layers::tests::layers;
use crate::math::{RVec3, to_vec3a};
use crate::shape::{BoxShape, ShapeSettings};
use crate::step::tests::Ctx;
use crate::stream::StreamReader;
use crate::test_util::assert_vec_approx;

/// Lines, triangles and texts as a [`SimpleRenderer`] receives them.
#[derive(Default)]
pub(crate) struct Drawn {
    pub lines: Vec<(Vec3A, Vec3A, Color)>,
    pub triangles: Vec<([Vec3A; 3], Color)>,
    pub texts: Vec<(Vec3A, String, Color)>,
}

impl SimpleRenderer for Drawn {
    fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color) {
        self.lines.push((to_vec3a(from), to_vec3a(to), color));
    }
    fn draw_triangle(&mut self, v1: RVec3, v2: RVec3, v3: RVec3, color: Color, _: CastShadow) {
        self.triangles.push(([v1, v2, v3].map(to_vec3a), color));
    }
    fn draw_text_3d(&mut self, position: RVec3, text: &str, color: Color, _: f32) {
        self.texts
            .push((to_vec3a(position), text.to_owned(), color));
    }
}

pub(crate) fn simple() -> DebugRendererSimple<Drawn> {
    DebugRendererSimple::new(Drawn::default())
}

fn bounds_of(points: impl IntoIterator<Item = Vec3A>) -> AABox {
    let mut b = AABox::EMPTY;
    points.into_iter().for_each(|p| b.encapsulate(p));
    b
}

fn only_shapes() -> BodyDrawSettings {
    BodyDrawSettings::default()
}

#[test]
fn a_box_draws_its_12_triangles_at_its_transform() {
    let mut c = Ctx::default();
    let half = Vec3A::new(1.0, 2.0, 3.0);
    let rotation = Quat::from_rotation_y(0.5 * PI);
    let id = c.create_box(
        Vec3A::new(5.0, 6.0, 7.0),
        rotation,
        MotionType::Dynamic,
        layers::MOVING,
        half,
    );
    let mut r = simple();
    c.w.draw_bodies(&only_shapes(), &mut r, None);
    let tris = &r.backend.triangles;
    assert_eq!(tris.len(), 12);
    // Rotated a quarter turn about Y, the box spans 3 along X and 1 along Z.
    let b = bounds_of(tris.iter().flat_map(|t| t.0));
    assert_vec_approx(b.min, Vec3A::new(2.0, 4.0, 6.0), 1e-5);
    assert_vec_approx(b.max, Vec3A::new(8.0, 8.0, 8.0), 1e-5);
    // Dynamic bodies are colored by their index in the default mode.
    let expected = Color::distinct(id.index()) * Color::WHITE;
    assert!(tris.iter().all(|t| t.1 == expected));
}

#[test]
fn every_triangle_of_a_drawn_box_faces_outward() {
    let mut c = Ctx::default();
    let center = Vec3A::new(0.0, 3.0, 0.0);
    c.create_box(
        center,
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::ONE,
    );
    let mut r = simple();
    c.w.draw_bodies(&only_shapes(), &mut r, None);
    for ([a, b, c2], _) in &r.backend.triangles {
        let n = (*b - *a).cross(*c2 - *a);
        let mid = (*a + *b + *c2) / 3.0;
        assert!(n.dot(mid - center) > 0.0, "inward triangle {a} {b} {c2}");
    }
}

#[test]
fn wireframe_draws_the_36_triangle_edges_of_a_box_as_lines() {
    let mut c = Ctx::default();
    c.create_box(
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::ONE,
    );
    let mut r = simple();
    let s = BodyDrawSettings {
        draw_shape_wireframe: true,
        ..only_shapes()
    };
    c.w.draw_bodies(&s, &mut r, None);
    assert!(r.backend.triangles.is_empty());
    assert_eq!(r.backend.lines.len(), 36);
    assert!(
        r.backend
            .lines
            .iter()
            .all(|l| l.2 == Color::GREY * Color::WHITE)
    );
}

#[test]
fn a_sphere_draws_its_finest_level_near_the_camera_and_a_coarser_one_far_away() {
    let mut c = Ctx::default();
    c.create_sphere(Vec3A::ZERO, 1.0, MotionType::Static, layers::NON_MOVING);
    let count = |camera: Option<Vec3A>| {
        let mut r = simple();
        if let Some(p) = camera {
            r.set_camera_pos(crate::math::to_rvec3(p));
        }
        c.w.draw_bodies(&only_shapes(), &mut r, None);
        let b = bounds_of(r.backend.triangles.iter().flat_map(|t| t.0));
        assert_vec_approx(b.min, Vec3A::splat(-1.0), 1e-5);
        r.backend.triangles.len()
    };
    // 8 octants of 4^level triangles: level 4 without a camera or close by, level 1 far away.
    assert_eq!(count(None), 8 * 256);
    assert_eq!(count(Some(Vec3A::new(0.0, 0.0, 3.0))), 8 * 256);
    assert_eq!(count(Some(Vec3A::new(0.0, 0.0, 1000.0))), 8 * 4);
}

#[test]
fn geometry_outside_the_view_planes_is_not_drawn() {
    let mut c = Ctx::default();
    c.create_box(
        Vec3A::new(10.0, 0.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::ONE,
    );
    c.create_box(
        Vec3A::new(-10.0, 0.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::ONE,
    );
    let mut r = simple();
    // Only x >= 0 is visible.
    r.set_view_planes(&[Plane::new(Vec3A::X, 0.0)]);
    c.w.draw_bodies(&only_shapes(), &mut r, None);
    assert_eq!(r.backend.triangles.len(), 12);
    assert!(r.backend.triangles.iter().all(|t| t.0[0].x > 0.0));
}

#[test]
fn shape_color_modes_follow_motion_type_sleep_and_sensors() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    let kinematic = c.create_box(
        Vec3A::new(0.0, 5.0, 0.0),
        Quat::IDENTITY,
        MotionType::Kinematic,
        layers::MOVING,
        Vec3A::ONE,
    );
    let dynamic = c.create_box(
        Vec3A::new(5.0, 5.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::ONE,
    );
    let color_of = |c: &Ctx, mode, id: crate::body::BodyId| {
        let mut r = simple();
        let s = BodyDrawSettings {
            draw_shape_color: mode,
            ..only_shapes()
        };
        let filter = |b: &crate::body::Body| b.id() == id;
        c.w.draw_bodies(&s, &mut r, Some(&filter));
        // Sensors draw as wireframe.
        r.backend
            .triangles
            .first()
            .map_or_else(|| r.backend.lines[0].2, |t| t.1)
    };
    let w = |c: Color| c * Color::WHITE;
    assert_eq!(
        color_of(&c, ShapeColor::MotionTypeColor, floor),
        w(Color::GREY)
    );
    assert_eq!(
        color_of(&c, ShapeColor::MotionTypeColor, kinematic),
        w(Color::GREEN)
    );
    assert_eq!(
        color_of(&c, ShapeColor::SleepColor, dynamic),
        w(Color::YELLOW)
    );
    assert_eq!(
        color_of(&c, ShapeColor::ShapeTypeColor, dynamic),
        w(Color::GREEN)
    );
    assert_eq!(
        color_of(&c, ShapeColor::InstanceColor, floor),
        w(Color::distinct(floor.index()))
    );
    c.w.deactivate_body(dynamic);
    assert_eq!(color_of(&c, ShapeColor::SleepColor, dynamic), w(Color::RED));
    c.body_mut(dynamic).set_is_sensor(true);
    assert_eq!(
        color_of(&c, ShapeColor::MotionTypeColor, dynamic),
        w(Color::YELLOW)
    );
}

#[test]
fn bounds_transforms_and_velocity_are_drawn_as_lines() {
    let mut c = Ctx::default();
    let id = c.create_box(
        Vec3A::new(0.0, 2.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::ONE,
    );
    c.w.set_linear_velocity(id, Vec3A::new(3.0, 0.0, 0.0));
    let draw = |s: BodyDrawSettings| {
        let mut r = simple();
        c.w.draw_bodies(
            &BodyDrawSettings {
                draw_shape: false,
                ..s
            },
            &mut r,
            None,
        );
        r.backend
    };
    let d = draw(BodyDrawSettings {
        draw_bounding_box: true,
        ..only_shapes()
    });
    assert_eq!(d.lines.len(), 12);
    let b = bounds_of(d.lines.iter().flat_map(|l| [l.0, l.1]));
    assert_vec_approx(b.min, Vec3A::new(-1.0, 1.0, -1.0), 1e-5);
    // A coordinate system is 3 arrows of 3 lines each.
    let d = draw(BodyDrawSettings {
        draw_center_of_mass_transform: true,
        ..only_shapes()
    });
    assert_eq!(d.lines.len(), 9);
    assert_vec_approx(d.lines[0].1, Vec3A::new(0.2, 2.0, 0.0), 1e-6);
    let d = draw(BodyDrawSettings {
        draw_velocity: true,
        ..only_shapes()
    });
    assert_eq!(d.lines.len(), 6);
    assert_eq!(
        (d.lines[0].1, d.lines[0].2),
        (Vec3A::new(3.0, 2.0, 0.0), Color::GREEN)
    );
}

#[test]
fn mass_and_inertia_draw_the_equivalent_box_and_the_mass() {
    let mut c = Ctx::default();
    // Density 1000: 2 x 4 x 6 m is 48000 kg; the equivalent box is the box itself.
    let id = c.create_box(
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::new(1.0, 2.0, 3.0),
    );
    let mut r = simple();
    let s = BodyDrawSettings {
        draw_shape: false,
        draw_mass_and_inertia: true,
        ..only_shapes()
    };
    c.w.draw_bodies(&s, &mut r, None);
    let mass = 1.0 / c.body(id).motion_properties().unwrap().inverse_mass();
    assert_eq!(
        r.backend.texts,
        vec![(Vec3A::ZERO, format!("{mass:.2}"), Color::ORANGE)]
    );
    assert_eq!(r.backend.lines.len(), 12);
    let b = bounds_of(r.backend.lines.iter().flat_map(|l| [l.0, l.1]));
    let e = b.extent();
    let mut sorted = [e.x, e.y, e.z];
    sorted.sort_by(f32::total_cmp);
    for (got, want) in sorted.into_iter().zip([1.0, 2.0, 3.0]) {
        crate::test_util::assert_approx(got, want, 1e-3);
    }
}

#[test]
fn sleep_stats_show_the_timer_of_awake_dynamic_bodies() {
    let mut c = Ctx::default();
    c.create_floor();
    c.create_box(
        Vec3A::new(0.0, 1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::ONE,
    );
    c.simulate_single_step();
    let mut r = simple();
    let s = BodyDrawSettings {
        draw_shape: false,
        draw_sleep_stats: true,
        ..only_shapes()
    };
    c.w.draw_bodies(&s, &mut r, None);
    assert_eq!(r.backend.texts.len(), 1);
    assert!(r.backend.texts[0].1.starts_with("t: "));
    // Three markers of 3 lines.
    assert_eq!(r.backend.lines.len(), 9);
}

#[test]
fn compound_and_decorated_shapes_draw_their_children_in_place() {
    use crate::shape::{
        RotatedTranslatedShape, ScaledShape, SphereShape, StaticCompoundShapeSettings,
    };
    let mut c = Ctx::default();
    let mut settings = StaticCompoundShapeSettings::default();
    settings.add_shape(
        Vec3A::new(2.0, 0.0, 0.0),
        Quat::IDENTITY,
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.0)) as ShapeRef,
        0,
    );
    let scaled: ShapeRef = Arc::new(ScaledShape::new(
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.0)),
        Vec3A::new(2.0, 1.0, 1.0),
    ));
    settings.add_shape(Vec3A::new(-2.0, 0.0, 0.0), Quat::IDENTITY, scaled, 0);
    let shape = settings.create().unwrap();
    c.create_shape_body(
        shape,
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    let moved: ShapeRef = Arc::new(RotatedTranslatedShape::new(
        Vec3A::new(0.0, 5.0, 0.0),
        Quat::IDENTITY,
        Arc::new(SphereShape::new(1.0)) as ShapeRef,
    ));
    c.create_shape_body(
        moved,
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    let mut r = simple();
    r.set_camera_pos(RVec3::ZERO);
    c.w.draw_bodies(&only_shapes(), &mut r, None);
    let tris = &r.backend.triangles;
    let boxes: Vec<_> = tris.iter().filter(|t| t.0[0].y < 2.0).collect();
    assert_eq!(boxes.len(), 24);
    let b = bounds_of(boxes.iter().flat_map(|t| t.0));
    assert_vec_approx(b.min, Vec3A::new(-3.0, -0.5, -0.5), 1e-5);
    assert_vec_approx(b.max, Vec3A::new(2.5, 0.5, 0.5), 1e-5);
    let sphere = bounds_of(tris.iter().filter(|t| t.0[0].y >= 2.0).flat_map(|t| t.0));
    assert_vec_approx(sphere.center(), Vec3A::new(0.0, 5.0, 0.0), 1e-5);
}

#[test]
fn a_mesh_is_made_into_a_batch_once_and_reused_while_drawn() {
    use crate::geometry::IndexedTriangle;
    use crate::shape::MeshShapeSettings;
    let mut c = Ctx::default();
    let vertices = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
    ];
    let triangles = vec![IndexedTriangle::new(0, 2, 1), IndexedTriangle::new(1, 2, 3)];
    let mesh = MeshShapeSettings::new(vertices, triangles, Vec::new())
        .create()
        .unwrap();
    c.create_shape_body(
        mesh,
        Vec3A::new(0.0, 1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    let mut rec = DebugRendererRecorder::new(Vec::new());
    for _ in 0..3 {
        c.w.draw_bodies(&only_shapes(), &mut rec, None);
        rec.next_frame();
        rec.end_frame();
    }
    assert_eq!(rec.geometry_cache().cached_geometries(), 1);
    let mut playback = DebugRendererPlayback::new();
    let mut r = simple();
    playback
        .parse(&mut r, &mut StreamReader::new(rec.stream()))
        .unwrap();
    assert_eq!(playback.num_frames(), 3);
    playback.draw_frame(&mut r, 2);
    let b = bounds_of(r.backend.triangles.iter().flat_map(|t| t.0));
    assert_eq!(r.backend.triangles.len(), 2);
    assert_vec_approx(b.min, Vec3A::new(0.0, 1.0, 0.0), 1e-6);
    assert_vec_approx(b.max, Vec3A::new(1.0, 1.0, 1.0), 1e-6);
    // Not drawn for a frame, the batch is dropped.
    rec.next_frame();
    rec.next_frame();
    assert_eq!(rec.geometry_cache().cached_geometries(), 0);
}

#[test]
fn triangle_outlines_show_active_mesh_edges_and_face_outlines_the_hull_faces() {
    use crate::geometry::IndexedTriangle;
    use crate::shape::{ConvexHullShapeSettings, MeshShapeSettings};
    let mut c = Ctx::default();
    // A flat quad: its 4 border edges are active, the shared diagonal is not.
    let vertices = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
    ];
    let triangles = vec![IndexedTriangle::new(0, 2, 1), IndexedTriangle::new(1, 2, 3)];
    let mesh = MeshShapeSettings::new(vertices, triangles, Vec::new())
        .create()
        .unwrap();
    let corners = (0..8)
        .map(|i| Vec3A::new((i & 1) as f32, ((i >> 1) & 1) as f32, (i >> 2) as f32))
        .collect();
    let hull = ConvexHullShapeSettings::new(corners).create().unwrap();
    for (shape, y) in [(mesh, 1.0), (hull, 5.0)] {
        c.create_shape_body(
            shape,
            Vec3A::new(0.0, y, 0.0),
            Quat::IDENTITY,
            MotionType::Static,
            MotionQuality::Discrete,
            layers::NON_MOVING,
            Activation::DontActivate,
        );
    }
    let s = BodyDrawSettings {
        draw_shape: false,
        draw_triangle_outlines: true,
        draw_face_outlines: true,
        ..Default::default()
    };
    let mut r = simple();
    c.w.draw_bodies(&s, &mut r, None);
    let lines = &r.backend.lines;
    let of = |color| lines.iter().filter(move |l| l.2 == color);
    // 4 active edges as arrows of 3 lines, all in the mesh at y = 1.
    assert_eq!(of(Color::GREEN).count(), 4 * 3);
    assert!(of(Color::GREEN).all(|l| l.1.y == 1.0));
    // The diagonal once per triangle, and the hull's 6 square faces.
    let grey: Vec<_> = of(Color::GREY).collect();
    assert_eq!(grey.len(), 2 + 6 * 4);
    assert_eq!(grey.iter().filter(|l| l.0.y == 1.0).count(), 2);
    assert!(nothing_drawn_without(
        BodyDrawSettings {
            draw_shape: false,
            ..Default::default()
        },
        &c
    ));
}

#[test]
fn mesh_triangle_groups_color_each_leaf_of_the_tree_on_its_own() {
    use crate::geometry::IndexedTriangle;
    use crate::shape::MeshShapeSettings;
    let mut c = Ctx::default();
    // A 4 x 4 grid of quads, 32 triangles, at most 4 per leaf.
    let vertices = (0..25)
        .map(|i| Vec3::new((i % 5) as f32, 0.0, (i / 5) as f32))
        .collect();
    let triangles = (0..16)
        .flat_map(|q| {
            let i = q % 4 + 5 * (q / 4);
            [
                IndexedTriangle::new(i, i + 5, i + 1),
                IndexedTriangle::new(i + 1, i + 5, i + 6),
            ]
        })
        .collect();
    let mut settings = MeshShapeSettings::new(vertices, triangles, Vec::new());
    settings.max_triangles_per_leaf = 4;
    c.create_shape_body(
        settings.create().unwrap(),
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    let mut s = BodyDrawSettings {
        draw_shape_color: ShapeColor::MaterialColor,
        ..Default::default()
    };
    let colors = |s: &BodyDrawSettings| {
        let mut r = simple();
        c.w.draw_bodies(s, &mut r, None);
        assert_eq!(r.backend.triangles.len(), 32);
        let mut count = HashMap::new();
        for t in &r.backend.triangles {
            *count.entry(t.1.to_array()).or_insert(0) += 1;
        }
        count
    };
    // One material, one color.
    assert_eq!(colors(&s).len(), 1);
    s.draw_mesh_triangle_groups = true;
    let groups = colors(&s);
    let expected: HashMap<_, _> = (0..8)
        .map(|i| ((Color::distinct(i) * Color::WHITE).to_array(), 4))
        .collect();
    assert_eq!(groups, expected);
    // Turned off again, the cached geometry of the other mode is not used.
    s.draw_mesh_triangle_groups = false;
    assert_eq!(colors(&s).len(), 1);
}

fn nothing_drawn_without(s: BodyDrawSettings, c: &Ctx) -> bool {
    let mut r = simple();
    c.w.draw_bodies(&s, &mut r, None);
    r.backend.lines.is_empty() && r.backend.triangles.is_empty()
}

#[test]
fn recorded_frames_play_back_the_same_draw_calls() {
    let mut c = Ctx::default();
    c.create_floor();
    c.create_box(
        Vec3A::new(0.0, 3.0, 0.0),
        Quat::from_rotation_x(0.3),
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::ONE,
    );
    c.create_sphere(
        Vec3A::new(3.0, 3.0, 0.0),
        0.5,
        MotionType::Dynamic,
        layers::MOVING,
    );
    let all = BodyDrawSettings {
        draw_bounding_box: true,
        draw_velocity: true,
        draw_mass_and_inertia: true,
        ..only_shapes()
    };
    let mut rec = DebugRendererRecorder::new(Vec::new());
    let mut direct = Vec::new();
    for _ in 0..4 {
        c.simulate_single_step();
        c.w.draw_bodies(&all, &mut rec, None);
        rec.draw_text_3d(RVec3::ZERO, "frame", Color::WHITE, 0.5);
        let mut r = simple();
        r.set_camera_pos(RVec3::ZERO);
        c.w.draw_bodies(&all, &mut r, None);
        r.draw_text_3d(RVec3::ZERO, "frame", Color::WHITE, 0.5);
        direct.push(r.backend);
        rec.end_frame();
        rec.next_frame();
    }
    let bytes = rec.into_stream();
    let mut playback = DebugRendererPlayback::new();
    let mut r = simple();
    r.set_camera_pos(RVec3::ZERO);
    playback
        .parse(&mut r, &mut StreamReader::new(&bytes))
        .unwrap();
    assert_eq!(playback.num_frames(), 4);
    for (i, want) in direct.iter().enumerate() {
        r.backend = Drawn::default();
        playback.draw_frame(&mut r, i);
        let got = &r.backend;
        assert_eq!(got.lines, want.lines, "frame {i}");
        assert_eq!(got.triangles.len(), want.triangles.len(), "frame {i}");
        for (g, w) in got.triangles.iter().zip(&want.triangles) {
            assert_eq!(g.1, w.1);
            for k in 0..3 {
                assert_vec_approx(g.0[k], w.0[k], 1e-5);
            }
        }
        assert_eq!(got.texts, want.texts);
    }
    // A truncated stream reports an error and keeps the frames before it.
    let mut partial = DebugRendererPlayback::new();
    let err = partial.parse(&mut r, &mut StreamReader::new(&bytes[..bytes.len() - 3]));
    assert!(err.is_err());
    assert_eq!(partial.num_frames(), 3);
}

#[test]
fn primitive_helpers_draw_where_they_are_asked_to() {
    let mut r = simple();
    r.draw_arrow(
        RVec3::ZERO,
        crate::math::to_rvec3(Vec3A::new(0.0, 0.0, 2.0)),
        Color::RED,
        0.1,
    );
    assert_eq!(r.backend.lines.len(), 3);
    r.backend = Drawn::default();
    r.draw_wire_sphere(RVec3::ZERO, 2.0, Color::RED, 1);
    // 8 octants of 4 triangles of 3 edges, every point on the sphere.
    assert_eq!(r.backend.lines.len(), 8 * 4 * 3);
    assert!(
        r.backend
            .lines
            .iter()
            .all(|l| (l.0.length() - 2.0).abs() < 1e-5)
    );
    r.backend = Drawn::default();
    r.draw_capsule(
        &Affine3A::IDENTITY,
        1.0,
        0.5,
        Color::WHITE,
        CastShadow::On,
        DrawMode::Solid,
    );
    let b = bounds_of(r.backend.triangles.iter().flat_map(|t| t.0));
    assert_vec_approx(b.min, Vec3A::new(-0.5, -1.5, -0.5), 1e-5);
    r.backend = Drawn::default();
    r.draw_cylinder(
        &Affine3A::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        2.0,
        1.0,
        Color::WHITE,
        CastShadow::On,
        DrawMode::Solid,
    );
    let b = bounds_of(r.backend.triangles.iter().flat_map(|t| t.0));
    assert_vec_approx(b.min, Vec3A::new(-1.0, -1.0, -1.0), 1e-5);
    assert_vec_approx(b.max, Vec3A::new(1.0, 3.0, 1.0), 1e-5);
    r.backend = Drawn::default();
    // A quarter pie of radius 2 in the XZ plane starting at +X.
    r.draw_pie(
        RVec3::ZERO,
        2.0,
        Vec3A::Y,
        Vec3A::X,
        0.0,
        0.5 * PI,
        Color::WHITE,
        CastShadow::On,
        DrawMode::Solid,
    );
    assert_eq!(r.backend.triangles.len(), 16);
    let b = bounds_of(r.backend.triangles.iter().flat_map(|t| t.0));
    assert_vec_approx(b.min, Vec3A::new(0.0, 0.0, -2.0), 1e-5);
    assert_vec_approx(b.max, Vec3A::new(2.0, 0.0, 0.0), 1e-5);
}
