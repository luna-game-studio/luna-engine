//! What the geometry algorithms draw of their intermediate states.

use super::*;
use crate::geometry::{
    ConvexHullBuilder, ConvexHullBuilder2D, EpaPenetrationDepth, EpaStatus, GjkClosestPoint, Sphere,
};

fn cube_with_inner_points() -> Vec<Vec3A> {
    let mut p: Vec<Vec3A> = (0..8)
        .map(|i| Vec3A::new((i & 1) as f32, ((i >> 1) & 1) as f32, (i >> 2) as f32) - 0.5)
        .collect();
    p.extend([Vec3A::splat(0.1), Vec3A::new(-0.2, 0.1, 0.3)]);
    p
}

#[test]
fn a_drawn_hull_is_the_same_hull_and_shows_its_steps_right_of_the_origin() {
    let points = cube_with_inner_points();
    let mut plain = ConvexHullBuilder::new(&points);
    let plain_result = plain.initialize(usize::MAX, 1e-3);
    let mut drawn = ConvexHullBuilder::new(&points);
    let (result, list) = drawn.initialize_drawn(usize::MAX, 1e-3);
    assert_eq!(result, plain_result);
    assert_eq!(drawn.faces().len(), plain.faces().len());
    // At 10 times scale, the first state is centered on the points' mean (x = -0.01) moved
    // right by the hull width plus 0.5.
    assert!(!list.triangles.is_empty());
    let xs = list
        .triangles
        .iter()
        .flat_map(|t| t.0)
        .map(|p| to_vec3a(p).x);
    let (min, max) = xs.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
    assert!((min - 10.1).abs() < 1e-3, "{min}");
    // Several states, one hull width (1.5, drawn 15) apart.
    assert!(max > 40.0, "{max}");
    // Points being added are labeled with their index.
    assert!(list.texts.iter().any(|t| t.1 == "7"));
}

#[test]
fn a_drawn_flat_hull_shows_the_steps_of_the_2d_hull() {
    let points: Vec<Vec3A> = (0..5)
        .flat_map(|x| (0..5).map(move |y| Vec3A::new(x as f32, y as f32, 0.0)))
        .collect();
    let mut plain = ConvexHullBuilder2D::new(&points);
    let plain_result = plain.initialize(0, 4, 24, usize::MAX, 1e-3);
    let mut drawn = ConvexHullBuilder2D::new(&points);
    let (result, list) = drawn.initialize_drawn(0, 4, 24, usize::MAX, 1e-3);
    assert_eq!(result, plain_result);
    // Each state: an arrow per edge in its own color and a green normal arrow per edge.
    let green = list.lines.iter().filter(|l| l.2 == Color::GREEN).count();
    assert!(green >= 2 * 3 * 3, "{green}");
    assert!(list.lines.iter().any(|l| l.2 == Color::distinct(0)));
    // A flat 3D hull draws them too.
    let mut flat = ConvexHullBuilder::new(&points);
    let (_, list) = flat.initialize_drawn(usize::MAX, 1e-3);
    assert!(list.lines.iter().any(|l| l.2 == Color::GREEN));
}

#[test]
fn drawn_gjk_finds_the_same_closest_points_and_draws_them() {
    let (a, b) = (
        Sphere::new(Vec3A::ZERO, 1.0),
        Sphere::new(Vec3A::new(3.0, 0.0, 0.0), 1.0),
    );
    let run = |draw: Option<&mut StateDrawer>| {
        let mut gjk = GjkClosestPoint::default();
        let (mut v, mut pa, mut pb) = (Vec3A::X, Vec3A::ZERO, Vec3A::ZERO);
        let d = match draw {
            Some(d) => {
                gjk.closest_points_drawn(&a, &b, 1e-4, f32::MAX, &mut v, &mut pa, &mut pb, d)
            }
            None => gjk.closest_points(&a, &b, 1e-4, f32::MAX, &mut v, &mut pa, &mut pb),
        };
        (d, v, pa, pb)
    };
    let mut r = simple();
    let mut drawer = StateDrawer::new(&mut r);
    let drawn = run(Some(&mut drawer));
    let offset = drawer.offset;
    assert_eq!(drawn, run(None));
    // Every state moved the offset right past the Minkowski difference (4 wide) plus 2.
    assert!(offset.x >= 12.0, "{offset}");
    // The closest points on A (green) and B (purple), at the last state's offset.
    let purple: Vec<_> = r
        .backend
        .lines
        .iter()
        .filter(|l| l.2 == Color::PURPLE)
        .collect();
    assert_eq!(purple.len(), 3);
    let center = to_vec3a(0.5 * (purple[0].0 + purple[0].1));
    assert_vec_approx(
        center.with_x(center.x % 6.0),
        Vec3A::new(2.0, 0.0, 0.0),
        1e-3,
    );
    // The Minkowski difference is a solid yellow sphere.
    assert!(
        r.backend
            .triangles
            .iter()
            .any(|t| t.1 == Color::YELLOW * Color::WHITE)
    );
}

#[test]
fn drawn_epa_finds_the_same_penetration_and_labels_its_stages() {
    let (a, b) = (
        Sphere::new(Vec3A::ZERO, 1.0),
        Sphere::new(Vec3A::new(1.5, 0.0, 0.0), 1.0),
    );
    let run = |draw: Option<&mut StateDrawer>| {
        let mut epa = EpaPenetrationDepth::default();
        let (mut v, mut pa, mut pb) = (Vec3A::X, Vec3A::ZERO, Vec3A::ZERO);
        let status =
            epa.penetration_depth_step_gjk(&a, 0.0, &b, 0.0, 1e-4, &mut v, &mut pa, &mut pb);
        assert_eq!(status, EpaStatus::Indeterminate);
        let hit = match draw {
            Some(d) => {
                epa.penetration_depth_step_epa_drawn(&a, &b, 1e-4, &mut v, &mut pa, &mut pb, d)
            }
            None => epa.penetration_depth_step_epa(&a, &b, 1e-4, &mut v, &mut pa, &mut pb),
        };
        (hit, v, pa, pb)
    };
    let mut r = simple();
    let drawn = run(Some(&mut StateDrawer::new(&mut r)));
    assert_eq!(drawn, run(None));
    assert!(drawn.0);
    let labels: Vec<&str> = r.backend.texts.iter().map(|t| t.1.as_str()).collect();
    for stage in [
        "Complete hull",
        "Ensure origin in hull",
        "Main algorithm",
        "Closest found",
    ] {
        assert!(labels.contains(&stage), "{stage} missing from {labels:?}");
    }
    // Support points added in the main loop are purple markers.
    assert!(r.backend.lines.iter().any(|l| l.2 == Color::PURPLE));
    assert!(r.backend.triangles.len() > 10);
}
