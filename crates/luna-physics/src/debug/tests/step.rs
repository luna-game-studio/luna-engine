//! What the world draws while it steps.

use super::*;
use crate::body::{BodyCreationSettings, BodyId};
use crate::math::to_rvec3;
use crate::shape::{ConvexHullShapeSettings, ShapeRef, SphereShape};
use crate::step::tests::parallel::{busy_scene, hash_bodies, pool};
use crate::step::{PhysicsStepListener, StepListenerContext};
use crate::world::PhysicsWorld;

/// A box resting on the floor, its bottom 1 cm into it.
fn box_on_floor() -> Ctx {
    let mut c = Ctx::default();
    c.create_floor();
    c.create_box(
        Vec3A::new(0.0, 0.49, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.5),
    );
    c
}

fn drawing(c: &mut Ctx, settings: StepDrawSettings) -> DebugDrawList {
    c.w.set_step_draw_settings(settings);
    c.simulate_single_step();
    c.w.step_drawing().clone()
}

/// Lines of `color`, also those of shapes drawn in it (their white vertices tint it a little).
fn lines_of(d: &DebugDrawList, color: Color) -> Vec<(Vec3A, Vec3A)> {
    d.lines
        .iter()
        .filter(|l| l.2 == color || l.2 == color * Color::WHITE)
        .map(|l| (to_vec3a(l.0), to_vec3a(l.1)))
        .collect()
}

/// Centers of the markers of `color`: lines of `2 size` along Y, X and Z through one point.
fn marker_centers(d: &DebugDrawList, color: Color, size: f32) -> Vec<Vec3A> {
    let lines = lines_of(d, color);
    let along = |l: (Vec3A, Vec3A), axis: Vec3A| {
        (l.1 - l.0)
            .abs_diff_eq(2.0 * size * axis, 1e-4)
            .then_some(0.5 * (l.0 + l.1))
    };
    lines
        .windows(3)
        .filter_map(|w| {
            let c = along(w[0], Vec3A::Y)?;
            let same = |l, axis| along(l, axis).is_some_and(|p| p.abs_diff_eq(c, 1e-4));
            (same(w[1], Vec3A::X) && same(w[2], Vec3A::Z)).then_some(c)
        })
        .collect()
}

fn is_box_corner_on_floor(p: Vec3A) -> bool {
    p.y.abs() < 0.02 && (p.x.abs() - 0.5).abs() < 0.02 && (p.z.abs() - 0.5).abs() < 0.02
}

#[test]
fn nothing_is_drawn_while_step_drawing_is_off() {
    let mut c = box_on_floor();
    assert!(drawing(&mut c, StepDrawSettings::default()).is_empty());
}

#[test]
fn contact_points_mark_both_sides_of_every_hit_and_the_penetration_axis() {
    let mut c = box_on_floor();
    let d = drawing(
        &mut c,
        StepDrawSettings {
            contact_point: true,
            ..Default::default()
        },
    );
    // One hit: a red marker and arrow on the box, a green marker on the floor.
    let red = lines_of(&d, Color::RED);
    assert_eq!(red.len(), 3 + 3);
    let on_floor = marker_centers(&d, Color::GREEN, 0.1);
    assert_eq!(on_floor.len(), 1);
    assert!(on_floor[0].y.abs() < 0.02, "{}", on_floor[0]);
    // The axis points from the box into the floor.
    let axis = red[3];
    assert_vec_approx(axis.1 - axis.0, -Vec3A::Y, 1e-3);
    assert!(d.triangles.is_empty() && d.texts.is_empty());
}

#[test]
fn supporting_faces_show_both_faces_the_clipped_face_and_the_points_that_remain() {
    let mut c = box_on_floor();
    let d = drawing(
        &mut c,
        StepDrawSettings {
            supporting_faces: true,
            ..Default::default()
        },
    );
    // The box's bottom face is the red polygon, 4 edges drawn as arrows (3 lines each).
    let red = lines_of(&d, Color::RED);
    assert_eq!(red.len(), 4 * 3);
    assert!(red.chunks(3).all(|a| is_box_corner_on_floor(a[0].0)));
    // The floor's face is far bigger.
    let green = lines_of(&d, Color::GREEN);
    assert_eq!(green.len(), 4 * 3);
    assert!(green.chunks(3).all(|a| a[0].0.x.abs() == 100.0));
    // Plane normal of face 1 and the 4 remaining points on the box.
    let kept = marker_centers(&d, Color::YELLOW, 0.1);
    assert_eq!(kept.len(), 4);
    assert!(kept.into_iter().all(is_box_corner_on_floor));
    assert_eq!(marker_centers(&d, Color::ORANGE, 0.1).len(), 4);
}

#[test]
fn contact_point_reduction_shows_the_points_kept_of_a_larger_manifold() {
    let mut c = Ctx::default();
    c.create_floor();
    // An octagonal prism standing on the floor: its bottom face gives 8 contact points.
    let points = (0..16)
        .map(|i| {
            let a = (i % 8) as f32 * PI / 4.0;
            Vec3A::new(a.cos(), if i < 8 { -0.5 } else { 0.5 }, a.sin())
        })
        .collect();
    let hull = ConvexHullShapeSettings::new(points).create().unwrap();
    c.create_shape_body(
        hull,
        Vec3A::new(0.0, 0.49, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        layers::MOVING,
        Activation::Activate,
    );
    let d = drawing(
        &mut c,
        StepDrawSettings {
            contact_point_reduction: true,
            ..Default::default()
        },
    );
    // The 8 points as an outline of arrows, the first axis and the 4 points kept.
    assert_eq!(lines_of(&d, Color::ORANGE).len(), 8 * 3);
    assert_eq!(lines_of(&d, Color::RED).len(), 3);
    let kept = marker_centers(&d, Color::GREEN, 0.1);
    assert_eq!(kept.len(), 4);
    for p in kept {
        assert!(p.y.abs() < 0.02 && (p.length() - 1.0).abs() < 0.05, "{p}");
    }
}

#[test]
fn contact_manifolds_are_drawn_as_made_new_ones_orange_and_cached_ones_yellow() {
    let mut c = box_on_floor();
    let settings = StepDrawSettings {
        contact_manifolds: true,
        ..Default::default()
    };
    let first = drawing(&mut c, settings);
    // Four outline arrows of a new manifold.
    assert_eq!(lines_of(&first, Color::ORANGE).len(), 4 * 3);
    assert!(lines_of(&first, Color::YELLOW).is_empty());
    let corners = marker_centers(&first, Color::CYAN, 0.1);
    assert_eq!(corners.len(), 4);
    assert!(corners.into_iter().all(is_box_corner_on_floor));
    // At rest the pair comes from the contact cache.
    for _ in 0..10 {
        c.simulate_single_step();
    }
    let resting = drawing(&mut c, settings);
    assert_eq!(lines_of(&resting, Color::YELLOW).len(), 4 * 3);
    assert!(lines_of(&resting, Color::ORANGE).is_empty());
}

#[test]
fn a_linear_cast_body_draws_its_sweep_and_where_it_hit() {
    let mut c = Ctx::default();
    c.create_floor();
    let id = c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::splat(0.25), 0.05)),
        Vec3A::new(0.0, 1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::LinearCast,
        layers::MOVING,
        Activation::Activate,
    );
    c.body_mut(id)
        .set_linear_velocity(Vec3A::new(0.0, -120.0, 0.0));
    let d = drawing(
        &mut c,
        StepDrawSettings {
            motion_quality_linear_cast: true,
            ..Default::default()
        },
    );
    let y_range = |color| {
        let lines = lines_of(&d, color);
        assert!(!lines.is_empty(), "{color:?}");
        let ys = lines.iter().flat_map(|l| [l.0.y, l.1.y]);
        ys.clone().fold(f32::MAX, f32::min)..ys.fold(f32::MIN, f32::max)
    };
    // The start shape and the motion arrow (2 m down), the end shape 2 m lower.
    let green = y_range(Color::GREEN);
    assert!(
        (green.end - 1.25).abs() < 0.01 && (green.start + 1.0).abs() < 0.01,
        "{green:?}"
    );
    let red = y_range(Color::RED);
    assert!((red.start + 1.25).abs() < 0.01 && (red.end + 0.75).abs() < 0.01);
    // Stopped on the floor: the shape there (bottom at y = 0) and the normal pointing up.
    let yellow = y_range(Color::YELLOW);
    assert!(
        yellow.start.abs() < 0.02 && (yellow.end - 1.0).abs() < 0.02,
        "{yellow:?}"
    );
    assert!(!lines_of(&d, Color::ORANGE).is_empty());
    assert!(!lines_of(&d, Color::PURPLE).is_empty());
}

/// Two triangles sharing the edge x = 0 (left one at x < 0), flat at y = 0.
fn two_triangle_mesh() -> ShapeRef {
    use crate::geometry::IndexedTriangle;
    use crate::shape::MeshShapeSettings;
    let vertices = vec![
        Vec3::new(-1.0, 0.0, 1.0),
        Vec3::new(0.0, 0.0, -1.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
    ];
    let triangles = vec![IndexedTriangle::new(0, 2, 1), IndexedTriangle::new(1, 2, 3)];
    MeshShapeSettings::new(vertices, triangles, Vec::new())
        .create()
        .unwrap()
}

/// A sphere of radius 0.5 sunk 1 cm into the right triangle of [`two_triangle_mesh`], close
/// enough to the shared edge to touch the left one too.
fn sphere_next_to_an_internal_edge() -> Ctx {
    let mut c = Ctx::default();
    c.create_shape_body(
        two_triangle_mesh(),
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    let mut s = BodyCreationSettings::new(
        Arc::new(SphereShape::new(0.5)),
        RVec3::new(0.05, 0.49, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.enhanced_internal_edge_removal = true;
    c.create_body(&s, Activation::Activate);
    c
}

#[test]
fn internal_edge_removal_shows_accepted_faces_and_the_voided_edge_hit_it_drops() {
    let mut c = sphere_next_to_an_internal_edge();
    let d = drawing(
        &mut c,
        StepDrawSettings {
            internal_edge_removal: true,
            ..Default::default()
        },
    );
    // The face contact with the right triangle: its outline and the penetration axis (green).
    let green = lines_of(&d, Color::GREEN);
    assert_eq!(green.len(), 3 + 3);
    assert!(
        green[..3]
            .iter()
            .all(|l| l.0.y.abs() < 1e-6 && l.0.x > -1e-6)
    );
    assert_vec_approx(green[3].1 - green[3].0, -Vec3A::Y, 1e-3);
    // The edge hit with the left triangle touches only voided vertices: drawn red with its
    // index and depth, outline, axis and both edge vertices, and dropped.
    let red = lines_of(&d, Color::RED);
    assert_eq!(red.len(), 3 + 3 + 2 * 3);
    assert!(red[..3].iter().all(|l| l.0.y.abs() < 1e-6 && l.0.x < 1e-6));
    let ends = marker_centers(&d, Color::RED, 0.1);
    assert_eq!(ends.len(), 2);
    assert!(
        ends.iter()
            .all(|p| p.x.abs() < 1e-6 && (p.z.abs() - 1.0).abs() < 1e-6),
        "{ends:?}"
    );
    assert_eq!(d.texts.len(), 1);
    assert!(d.texts[0].1.starts_with("0: "), "{}", d.texts[0].1);
    assert_eq!(d.texts[0].2, Color::RED);
    // Only the face contact became a contact constraint.
    assert_eq!(c.w.num_contact_constraints(), 1);
}

/// A flat 8 x 8 height field at (10, 0, 0) and a box resting on it at (13.5, 0.49, 3.5).
fn box_on_height_field() -> Ctx {
    use crate::shape::HeightFieldShapeSettings;
    let mut c = Ctx::default();
    let samples = [0.0; 64];
    let hf = HeightFieldShapeSettings::new(&samples, Vec3A::ZERO, Vec3A::ONE, 8)
        .create()
        .unwrap();
    c.create_shape_body(
        hf,
        Vec3A::new(10.0, 0.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    );
    c.create_box(
        Vec3A::new(13.5, 0.49, 3.5),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.5),
    );
    c
}

#[test]
fn a_height_field_walk_shows_the_boxes_it_tests_and_the_triangles_it_visits() {
    let mut c = box_on_height_field();
    let d = drawing(
        &mut c,
        StepDrawSettings {
            height_field_walk: true,
            ..Default::default()
        },
    );
    let in_height_field =
        |p: Vec3A| (10.0..=17.0).contains(&p.x) && (0.0..=7.0).contains(&p.z) && p.y.abs() < 1e-5;
    // The triangles visited lie in the height field, around the box.
    let white = lines_of(&d, Color::WHITE);
    assert!(!white.is_empty() && white.len().is_multiple_of(3));
    assert!(
        white
            .iter()
            .all(|l| in_height_field(l.0) && in_height_field(l.1))
    );
    assert!(
        white
            .iter()
            .any(|l| (l.0 - Vec3A::new(13.5, 0.0, 3.5)).length() < 1.5)
    );
    // The grid cells and quarter blocks tested, as boxes in the height field.
    for color in [Color::GREEN, Color::YELLOW] {
        let boxes = lines_of(&d, color);
        assert!(
            !boxes.is_empty() && boxes.len().is_multiple_of(12),
            "{color:?}"
        );
        assert!(boxes.iter().all(|l| in_height_field(l.0)), "{color:?}");
    }
    assert!(d.triangles.is_empty() && d.texts.is_empty());
}

/// Applies buoyancy below a surface at `surface_y` to a dynamic body of `shape` at (0, 5, 0) and
/// returns what that drew.
fn buoyancy_drawing(shape: ShapeRef, surface_y: f32) -> (Ctx, DebugDrawList) {
    let mut c = Ctx::default();
    let id = c.create_shape_body(
        shape,
        Vec3A::new(0.0, 5.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        layers::MOVING,
        Activation::Activate,
    );
    c.w.set_step_draw_settings(StepDrawSettings {
        submerged_volumes: true,
        ..Default::default()
    });
    let surface = to_rvec3(Vec3A::new(0.0, surface_y, 0.0));
    let gravity = Vec3A::new(0.0, -9.81, 0.0);
    let dt = 1.0 / 60.0;
    assert!(c.w.apply_buoyancy_impulse(
        id,
        surface,
        Vec3A::Y,
        1.0,
        0.5,
        0.05,
        Vec3A::ZERO,
        gravity,
        dt
    ));
    let d = c.w.step_drawing().clone();
    (c, d)
}

fn triangles_of(d: &DebugDrawList, color: Color) -> Vec<[Vec3A; 3]> {
    d.triangles
        .iter()
        .filter(|t| t.1 == color || t.1 == color * Color::WHITE)
        .map(|t| t.0.map(to_vec3a))
        .collect()
}

/// The marker of the body's center of buoyancy and the text with its volumes.
fn assert_body_center_of_buoyancy(d: &DebugDrawList, center: Vec3A, text: &str) {
    let markers = marker_centers(d, Color::WHITE, 2.0);
    assert_eq!(markers.len(), 1);
    assert_vec_approx(markers[0], center, 1e-4);
    assert_eq!(d.texts.len(), 1);
    assert_eq!(d.texts[0].1, text);
    assert_vec_approx(to_vec3a(d.texts[0].0), center, 1e-4);
}

/// Center of the red wire sphere of radius 0.05 the shape draws at its center of buoyancy.
fn shape_center_of_buoyancy(d: &DebugDrawList) -> Vec3A {
    let red = lines_of(d, Color::RED);
    assert!(!red.is_empty());
    let b = red.iter().fold(AABox::EMPTY, |mut b, l| {
        b.encapsulate(l.0);
        b.encapsulate(l.1);
        b
    });
    assert!(
        (b.extent() - Vec3A::splat(0.05)).abs().max_element() < 1e-4,
        "{b:?}"
    );
    b.center()
}

#[test]
fn submerged_volumes_show_the_cut_through_a_box_and_its_center_of_buoyancy() {
    // A 2 m cube half under water.
    let (mut c, d) = buoyancy_drawing(Arc::new(BoxShape::new(Vec3A::ONE, 0.05)), 5.0);
    // The cut at the surface, as green triangles with white edges, covers the 2 x 2 m section.
    let cut = triangles_of(&d, Color::GREEN);
    assert!(!cut.is_empty());
    assert!(cut.iter().flatten().all(|p| (p.y - 5.0).abs() < 1e-5));
    let area: f32 = cut
        .iter()
        .map(|[a, b, c]| 0.5 * (*b - *a).cross(*c - *a).length())
        .sum();
    assert!((area - 4.0).abs() < 1e-4, "{area}");
    assert_eq!(lines_of(&d, Color::WHITE).len(), 3 * cut.len() + 3);
    assert_vec_approx(
        shape_center_of_buoyancy(&d),
        Vec3A::new(0.0, 4.5, 0.0),
        1e-4,
    );
    assert_body_center_of_buoyancy(&d, Vec3A::new(0.0, 4.5, 0.0), "4.000 / 8.000");
    // Drawn before an update, it is kept through that update and gone after the next.
    c.simulate_single_step();
    assert_eq!(c.w.step_drawing(), &d);
    c.simulate_single_step();
    assert!(c.w.step_drawing().is_empty());
}

#[test]
fn submerged_volumes_show_the_circle_where_a_sphere_cuts_the_surface() {
    let (_, d) = buoyancy_drawing(Arc::new(SphereShape::new(1.0)), 5.5);
    // The circle of radius sqrt(1 - 0.5^2) at the surface.
    let disc = triangles_of(&d, Color::GREEN);
    assert!(!disc.is_empty());
    let points = || disc.iter().flatten();
    assert!(points().all(|p| (p.y - 5.5).abs() < 1e-5));
    let radius = points().map(|p| p.x.hypot(p.z)).fold(0.0, f32::max);
    assert!((radius - 0.75f32.sqrt()).abs() < 1e-4, "{radius}");
    // A cap of height 1.5: its center of buoyancy lies 0.75 * 0.5^2 / 1.5 = 0.125 below the center.
    let center = Vec3A::new(0.0, 4.875, 0.0);
    assert_vec_approx(shape_center_of_buoyancy(&d), center, 1e-4);
    let volume = PI / 3.0 * 1.5 * 1.5 * 1.5;
    let total = 4.0 / 3.0 * PI;
    assert_body_center_of_buoyancy(&d, center, &format!("{volume:.3} / {total:.3}"));
}

#[test]
fn drawing_is_kept_until_the_next_update_and_gone_when_turned_off() {
    let mut c = box_on_floor();
    let settings = StepDrawSettings {
        contact_point: true,
        ..Default::default()
    };
    let first = drawing(&mut c, settings);
    assert!(!first.is_empty());
    // Drawn again into another renderer.
    let mut r = simple();
    c.w.draw_step(&mut r);
    assert_eq!(r.backend.lines.len(), first.lines.len());
    // The next update replaces it.
    let second = drawing(&mut c, settings);
    assert!(second.lines.len() <= first.lines.len() + 9);
    c.w.set_step_draw_settings(StepDrawSettings::default());
    assert!(c.w.step_drawing().is_empty());
}

/// Per frame of the busy scene: the hash of every body and what the step drew.
fn frames(threads: usize, settings: StepDrawSettings, n: u32) -> Vec<(u64, DebugDrawList)> {
    pool(threads).install(|| {
        let (mut c, ids) = busy_scene(0, true);
        c.w.set_step_draw_settings(settings);
        (0..n)
            .map(|_| {
                c.simulate_single_step();
                (hash_bodies(&c, &ids), c.w.step_drawing().clone())
            })
            .collect()
    })
}

#[test]
fn drawing_changes_no_body_and_draws_the_same_on_one_and_on_eight_threads() {
    let all = StepDrawSettings {
        contact_point: true,
        supporting_faces: true,
        contact_point_reduction: true,
        contact_manifolds: true,
        motion_quality_linear_cast: true,
        internal_edge_removal: true,
        height_field_walk: true,
        submerged_volumes: true,
    };
    let n = 60;
    let off = frames(8, StepDrawSettings::default(), n);
    let one = frames(1, all, n);
    let eight = frames(8, all, n);
    for f in 0..n as usize {
        assert!(off[f].1.is_empty());
        assert_eq!(one[f].0, off[f].0, "frame {f} moved bodies differently");
        assert_eq!(eight[f].0, off[f].0, "frame {f} moved bodies differently");
        assert!(one[f].1 == eight[f].1, "frame {f} drew differently");
    }
    assert!(one.iter().any(|f| !f.1.lines.is_empty()));
}

/// Applies buoyancy below y = 1 to its bodies before every collision step.
struct Water(Vec<BodyId>);

impl PhysicsStepListener for Water {
    fn on_step(&self, context: &StepListenerContext, world: &mut PhysicsWorld) {
        for &id in &self.0 {
            world.apply_buoyancy_impulse(
                id,
                RVec3::new(0.0, 1.0, 0.0),
                Vec3A::Y,
                1.5,
                0.5,
                0.05,
                Vec3A::ZERO,
                Vec3A::new(0.0, -9.81, 0.0),
                context.delta_time,
            );
        }
    }
}

/// Boxes and spheres falling into water on a bumpy height field, every other one with enhanced
/// internal edge removal and every fifth one fast and swept by linear casts.
fn water_scene() -> (Ctx, Vec<BodyId>) {
    use crate::shape::HeightFieldShapeSettings;
    let mut c = Ctx::default();
    let n = 32;
    let samples: Vec<f32> = (0..n * n)
        .map(|i| 0.4 * ((i % n) as f32 * 0.7).sin() * ((i / n) as f32 * 0.5).cos())
        .collect();
    let hf = HeightFieldShapeSettings::new(&samples, Vec3A::new(-16.0, 0.0, -16.0), Vec3A::ONE, n)
        .create()
        .unwrap();
    let mut ids = vec![c.create_shape_body(
        hf,
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    )];
    for i in 0..60u32 {
        let shape: ShapeRef = if i % 2 == 0 {
            Arc::new(BoxShape::new(Vec3A::splat(0.4), 0.05))
        } else {
            Arc::new(SphereShape::new(0.4))
        };
        let grid = Vec3A::new(
            (i % 8) as f32,
            2.0 + 1.2 * (i / 8) as f32,
            ((i * 3) % 8) as f32,
        );
        let p = to_rvec3(2.0 * grid - Vec3A::new(8.0, 2.0, 8.0));
        let mut s = BodyCreationSettings::new(
            shape,
            p,
            Quat::from_rotation_x(0.3 * i as f32),
            MotionType::Dynamic,
            layers::MOVING,
        );
        s.enhanced_internal_edge_removal = i % 2 == 0;
        if i % 5 == 0 {
            s.motion_quality = MotionQuality::LinearCast;
            s.linear_velocity = Vec3A::new(0.0, -40.0, 0.0);
        }
        ids.push(c.create_body(&s, Activation::Activate));
    }
    c.w.add_step_listener(Arc::new(Water(ids[1..].to_vec())));
    (c, ids)
}

#[test]
fn query_drawing_changes_no_body_and_draws_the_same_on_one_and_on_eight_threads() {
    let all = StepDrawSettings {
        internal_edge_removal: true,
        height_field_walk: true,
        submerged_volumes: true,
        ..Default::default()
    };
    let run = |threads: usize, settings: StepDrawSettings| {
        pool(threads).install(|| {
            let (mut c, ids) = water_scene();
            c.w.set_step_draw_settings(settings);
            (0..90)
                .map(|_| {
                    c.simulate_single_step();
                    (hash_bodies(&c, &ids), c.w.step_drawing().clone())
                })
                .collect::<Vec<_>>()
        })
    };
    let off = run(8, StepDrawSettings::default());
    let one = run(1, all);
    let eight = run(8, all);
    for f in 0..off.len() {
        assert!(off[f].1.is_empty());
        assert_eq!(one[f].0, off[f].0, "frame {f} moved bodies differently");
        assert_eq!(eight[f].0, off[f].0, "frame {f} moved bodies differently");
        assert!(one[f].1 == eight[f].1, "frame {f} drew differently");
    }
    // Every part drew at some point: walks (white triangles), internal edge removal (green
    // faces), submerged cuts (green triangles) and the bodies' volumes.
    let drew = |f: &dyn Fn(&DebugDrawList) -> bool| one.iter().any(|(_, d)| f(d));
    assert!(drew(&|d| !lines_of(d, Color::WHITE).is_empty()));
    assert!(drew(&|d| !lines_of(d, Color::YELLOW).is_empty()));
    assert!(drew(&|d| !triangles_of(d, Color::GREEN).is_empty()));
    assert!(drew(&|d| d.texts.iter().any(|t| t.1.contains(" / "))));
    assert!(drew(&|d| d.texts.iter().any(|t| t.1.starts_with("0: "))));
}
