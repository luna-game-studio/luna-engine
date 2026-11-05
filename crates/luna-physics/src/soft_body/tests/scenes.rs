//! Soft body scenes: cross-checks against a build of the reference engine, acceptance scenes,
//! grouping, sleeping and determinism across thread counts.

use std::hash::{Hash, Hasher};
use std::time::Instant;

use super::*;
use crate::body::MotionType;
use crate::math::unit_spherical;

/// A hollow sphere from polar coordinates (uneven triangles, which pressure must cope with).
pub(super) fn create_sphere(radius: f32, num_theta: u32, num_phi: u32) -> SoftBodySharedSettings {
    let mut s = SoftBodySharedSettings::new();
    let point = |theta: f32, phi: f32| Vec3::from(radius * unit_spherical(theta, phi));
    s.vertices.push(Vertex::new(point(0.0, 0.0), 1.0));
    s.vertices.push(Vertex::new(point(PI, 0.0), 1.0));
    for theta in 1..num_theta - 1 {
        for phi in 0..num_phi {
            let p = point(
                PI * theta as f32 / (num_theta - 1) as f32,
                2.0 * PI * phi as f32 / num_phi as f32,
            );
            s.vertices.push(Vertex::new(p, 1.0));
        }
    }
    let index = |theta: u32, phi: u32| match theta {
        0 => 0,
        t if t == num_theta - 1 => 1,
        t => 2 + (t - 1) * num_phi + phi % num_phi,
    };
    for phi in 0..num_phi {
        for theta in 0..num_theta - 2 {
            let (a, b) = (index(theta, phi), index(theta + 1, phi + 1));
            s.add_face(Face::new(a, index(theta + 1, phi), b));
            if theta > 0 {
                s.add_face(Face::new(a, b, index(theta, phi + 1)));
            }
        }
        s.add_face(Face::new(
            index(num_theta - 2, phi + 1),
            index(num_theta - 2, phi),
            index(num_theta - 1, 0),
        ));
    }
    let attributes = VertexAttributes::new(1.0e-4, 1.0e-4, 1.0e-3, LraType::None);
    s.create_constraints(&[attributes], BendType::None, DEFAULT_ANGLE_TOLERANCE);
    s.optimize();
    s
}

/// A `n` x `n` cloth, 0.1 m spacing, pinned at its four corners.
fn create_cloth_pinned_at_corners(n: u32) -> SoftBodySharedSettings {
    let mut s = create_cloth(
        n,
        n,
        0.1,
        |x, z| {
            if (x == 0 || x == n - 1) && (z == 0 || z == n - 1) {
                0.0
            } else {
                1.0
            }
        },
        VertexAttributes::new(1.0e-5, 1.0e-5, 1.0e-5, LraType::None),
        BendType::None,
    );
    s.optimize();
    s
}

fn fnv(h: u64, v: u32) -> u64 {
    (h ^ v as u64).wrapping_mul(1_099_511_628_211)
}

fn hash_indices<const N: usize>(items: impl IntoIterator<Item = [u32; N]>) -> u64 {
    items
        .into_iter()
        .flatten()
        .fold(1_469_598_103_934_665_603, fnv)
}

#[test]
fn constraint_building_and_grouping_match_the_reference_engine() {
    // The reference engine's lists for these settings (edges, dihedral bends, LRAs, in order).
    let mut attributes = VertexAttributes::new(1.0e-4, 1.0e-4, 1.0e-3, LraType::GeodesicDistance);
    attributes.lra_max_distance_multiplier = 1.1;
    let mut s = create_cloth(
        6,
        6,
        0.2,
        |_, z| if z == 0 { 0.0 } else { 1.0 },
        attributes,
        BendType::Dihedral,
    );
    s.optimize();
    assert_eq!(s.edge_constraints.len(), 105);
    assert_eq!(s.dihedral_bend_constraints.len(), 65);
    assert_eq!(s.lra_constraints.len(), 30);
    assert_eq!(
        hash_indices(s.edge_constraints.iter().map(|e| e.vertex)),
        SMALL_CLOTH_EDGES
    );
    assert_eq!(
        hash_indices(s.dihedral_bend_constraints.iter().map(|d| d.vertex)),
        SMALL_CLOTH_DIHEDRAL_BENDS
    );
    assert_eq!(
        hash_indices(s.lra_constraints.iter().map(|l| l.vertex)),
        SMALL_CLOTH_LRAS
    );

    let cube = SoftBodySharedSettings::create_cube(6, 0.2);
    assert_eq!(cube.edge_constraints.len(), 540);
    assert_eq!(
        hash_indices(cube.edge_constraints.iter().map(|e| e.vertex)),
        17_310_688_561_779_377_827
    );
    assert_eq!(
        hash_indices(cube.volume_constraints.iter().map(|v| v.vertex)),
        2_938_689_927_845_981_889
    );
}

const SMALL_CLOTH_EDGES: u64 = 10_663_386_771_716_461_302;
const SMALL_CLOTH_DIHEDRAL_BENDS: u64 = 16_615_999_701_336_381_707;
const SMALL_CLOTH_LRAS: u64 = 4_548_468_610_933_398_217;

#[test]
fn optimize_puts_constraints_in_vertex_disjoint_groups() {
    const N: u32 = 40;
    let mut s = create_cloth(
        N,
        N,
        0.05,
        |x, z| {
            if (x == 0 || x == N - 1) && z == 0 {
                0.0
            } else {
                1.0
            }
        },
        VertexAttributes::new(1.0e-5, 1.0e-5, 1.0e-5, LraType::EuclideanDistance),
        BendType::Dihedral,
    );
    let edges_before = s.edge_constraints.clone();
    let bends_before = s.dihedral_bend_constraints.clone();
    let results = s.optimize();

    // Every constraint moved exactly once, to where the remap says.
    for (old, &new) in results.edge_remap.iter().enumerate() {
        assert_eq!(s.edge_constraints[new as usize], edges_before[old]);
    }
    for (old, &new) in results.dihedral_bend_remap.iter().enumerate() {
        assert_eq!(s.dihedral_bend_constraints[new as usize], bends_before[old]);
    }
    let mut sorted = results.lra_remap.clone();
    sorted.sort_unstable();
    assert!(sorted.iter().enumerate().all(|(i, &n)| i as u32 == n));

    // Parallel groups (all but the last) never share a vertex and hold at most a batch.
    let groups = &s.update_groups;
    assert!(groups.len() > 3);
    let mut owner = vec![usize::MAX; s.vertices.len()];
    let mut start = UpdateGroupStart::default();
    for (g, end) in groups[..groups.len() - 1].iter().enumerate() {
        let mut vertices: Vec<u32> = Vec::new();
        vertices.extend(
            s.edge_constraints[start.edge..end.edge_end as usize]
                .iter()
                .flat_map(|e| e.vertex),
        );
        vertices.extend(
            s.dihedral_bend_constraints[start.dihedral..end.dihedral_bend_end as usize]
                .iter()
                .flat_map(|d| d.vertex),
        );
        vertices.extend(
            s.lra_constraints[start.lra..end.lra_end as usize]
                .iter()
                .flat_map(|l| l.vertex),
        );
        for v in vertices {
            assert!(owner[v as usize] == usize::MAX || owner[v as usize] == g);
            owner[v as usize] = g;
        }
        assert!(owner.iter().filter(|&&o| o == g).count() <= VERTEX_CONSTRAINT_BATCH);
        start = UpdateGroupStart {
            edge: end.edge_end as usize,
            dihedral: end.dihedral_bend_end as usize,
            lra: end.lra_end as usize,
        };
    }
    let last = groups.last().unwrap();
    assert_eq!(last.edge_end as usize, s.edge_constraints.len());
    assert_eq!(
        last.dihedral_bend_end as usize,
        s.dihedral_bend_constraints.len()
    );
    assert_eq!(last.lra_end as usize, s.lra_constraints.len());
}

#[derive(Default)]
struct UpdateGroupStart {
    edge: usize,
    dihedral: usize,
    lra: usize,
}

/// Creates a scene and steps it 120 times at 60 Hz; returns body position, volume and the
/// world position of vertex `vertex`.
fn run_reference_scene(
    settings: SoftBodySharedSettings,
    position: Vec3A,
    vertex: usize,
    configure: impl FnOnce(&mut Ctx, &mut SoftBodyCreationSettings),
) -> (Vec3A, f32, Vec3A) {
    let mut c = Ctx::default();
    let mut sb = SoftBodyCreationSettings::new(
        Arc::new(settings),
        to_rvec3(position),
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.allow_sleeping = false;
    configure(&mut c, &mut sb);
    let id = add_soft_body(&mut c, &sb);
    c.simulate(2.0);
    (
        c.position(id),
        soft(&c, id).volume(),
        vertex_position(&c, id, vertex),
    )
}

#[test]
fn scenes_follow_the_reference_engine() {
    // Values from a build of the reference engine after 120 steps of the same scenes.
    let (position, _, v) = run_reference_scene(
        create_cloth_pinned_at_corners(20),
        Vec3A::Y * 2.0,
        210,
        |_, _| {},
    );
    assert_vec_approx(
        position,
        Vec3A::new(-0.0027464, 1.9069333, -0.0027722),
        2.0e-4,
    );
    assert_vec_approx(v, Vec3A::new(0.0463722, 1.8204739, 0.0459132), 2.0e-3);

    let (_, volume, v) =
        run_reference_scene(create_sphere(1.0, 10, 20), Vec3A::ZERO, 5, |c, sb| {
            c.zero_gravity();
            sb.pressure = 2000.0;
        });
    assert_approx(volume, 4.1225233, 1.0e-4);
    assert_vec_approx(v, Vec3A::new(0.2074453, 0.2802151, 0.9321195), 1.0e-4);

    let mut chain = create_rod_chain();
    chain.optimize();
    let (_, _, v) = run_reference_scene(chain, Vec3A::ZERO, 4, |_, sb| sb.num_iterations = 20);
    assert_vec_approx(v, Vec3A::new(1.9999187, -2.0007448, 0.0000002), 1.0e-5);
}

/// Steps until `id` falls asleep; false when it is still awake after `max_time`.
fn simulate_until_asleep(c: &mut Ctx, id: BodyId, max_time: f32) -> bool {
    for _ in 0..(max_time / c.dt) as u32 {
        c.simulate_single_step();
        if !c.w.is_active(id) {
            return true;
        }
    }
    false
}

#[test]
fn a_cloth_pinned_at_its_corners_settles_with_bounded_stretch() {
    let mut c = Ctx::default();
    let settings = Arc::new(create_cloth_pinned_at_corners(20));
    let sb = SoftBodyCreationSettings::new(
        settings.clone(),
        to_rvec3(Vec3A::Y * 2.0),
        Quat::IDENTITY,
        layers::MOVING,
    );
    let id = add_soft_body(&mut c, &sb);
    assert!(simulate_until_asleep(&mut c, id, 20.0));
    let mp = soft(&c, id);
    let stretch: Vec<f32> = settings
        .edge_constraints
        .iter()
        .map(|e| {
            let [a, b] = e.vertex.map(|v| mp.vertex(v as usize).position);
            (b - a).length() / e.rest_length
        })
        .collect();
    // Edges near the pinned corners carry the whole cloth; the rest barely stretch.
    assert!(stretch.iter().all(|&s| s < 1.2));
    assert!(stretch.iter().sum::<f32>() / (stretch.len() as f32) < 1.02);
    // It sags between the corners.
    let lowest = (0..mp.vertices().len())
        .map(|i| vertex_position(&c, id, i).y)
        .fold(f32::MAX, f32::min);
    assert!(lowest < 1.9 && lowest > 1.0, "{lowest}");
}

#[test]
fn a_pressurized_sphere_keeps_its_volume() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let mut s = SoftBodyCreationSettings::new(
        Arc::new(create_sphere(1.0, 10, 20)),
        RVec3::ZERO,
        Quat::IDENTITY,
        layers::MOVING,
    );
    s.pressure = 2000.0;
    let id = add_soft_body(&mut c, &s);
    let rest_volume = soft(&c, id).volume();
    c.simulate(1.0);
    let inflated = soft(&c, id).volume();
    assert!(inflated > rest_volume);
    c.simulate(3.0);
    assert_approx(soft(&c, id).volume(), inflated, 0.005 * inflated);
}

#[test]
fn a_horizontal_rod_chain_droops_and_comes_to_rest_keeping_its_length() {
    const N: u32 = 10;
    let mut s = SoftBodySharedSettings::new();
    for i in 0..=N {
        let inv_mass = if i == 0 { 0.0 } else { 1.0 };
        s.vertices
            .push(Vertex::new(Vec3::new(0.2 * i as f32, 0.0, 0.0), inv_mass));
    }
    for i in 0..N {
        s.rod_stretch_shear_constraints
            .push(RodStretchShear::new(i, i + 1, 0.0));
        if i > 0 {
            s.rod_bend_twist_constraints
                .push(RodBendTwist::new(i - 1, i, 1.0e-3));
        }
    }
    s.calculate_rod_properties();
    s.optimize();
    let mut c = Ctx::default();
    let mut sb =
        SoftBodyCreationSettings::new(Arc::new(s), RVec3::ZERO, Quat::IDENTITY, layers::MOVING);
    sb.num_iterations = 10;
    sb.linear_damping = 1.0;
    let id = add_soft_body(&mut c, &sb);
    assert!(simulate_until_asleep(&mut c, id, 15.0));
    let mp = soft(&c, id);
    for r in &mp.settings().rod_stretch_shear_constraints {
        let [a, b] = r.vertex.map(|v| mp.vertex(v as usize).position);
        assert_approx((b - a).length(), 0.2, 0.002);
    }
    // Bending stiffness holds it out sideways while it droops.
    let tip = vertex_position(&c, id, N as usize);
    assert!(tip.y < -0.5 && tip.x > 0.5, "{tip}");
}

#[test]
fn a_resting_soft_body_sleeps_until_a_rigid_body_touches_it() {
    let mut c = Ctx::default();
    let sb = SoftBodyCreationSettings::new(
        Arc::new(create_cloth_pinned_at_corners(10)),
        RVec3::ZERO,
        Quat::IDENTITY,
        layers::MOVING,
    );
    let id = add_soft_body(&mut c, &sb);
    assert_eq!(c.w.active_soft_bodies(), &[id]);
    assert!(simulate_until_asleep(&mut c, id, 10.0));
    let asleep: Vec<Vec3A> = soft(&c, id).vertices().iter().map(|v| v.position).collect();
    c.simulate(1.0);
    let still: Vec<Vec3A> = soft(&c, id).vertices().iter().map(|v| v.position).collect();
    assert_eq!(asleep, still);

    // A box landing on it wakes it.
    let bounds = *c.body(id).world_space_bounds();
    c.create_box(
        bounds.center() + Vec3A::Y * 0.5,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.1),
    );
    let mut woke = false;
    for _ in 0..30 {
        c.simulate_single_step();
        woke |= c.w.is_active(id);
    }
    assert!(woke);
}

/// Two cloths, a pressurized sphere, a cube and a rod chain plus falling boxes on a floor, boxes
/// landing on soft bodies and a swept sphere hitting one.
fn mixed_scene() -> (Ctx, Vec<BodyId>) {
    let mut c = Ctx::default();
    let mut ids = vec![c.create_floor()];
    let add = |c: &mut Ctx, settings: SoftBodySharedSettings, position: Vec3A, pressure: f32| {
        let mut sb = SoftBodyCreationSettings::new(
            Arc::new(settings),
            to_rvec3(position),
            Quat::from_rotation_y(0.3),
            layers::MOVING,
        );
        sb.pressure = pressure;
        add_soft_body(c, &sb)
    };
    ids.push(add(
        &mut c,
        create_cloth_pinned_at_corners(20),
        Vec3A::new(0.0, 3.0, 0.0),
        0.0,
    ));
    ids.push(add(
        &mut c,
        create_cloth_pinned_at_corners(12),
        Vec3A::new(3.0, 3.0, 0.0),
        0.0,
    ));
    ids.push(add(
        &mut c,
        create_sphere(0.5, 10, 20),
        Vec3A::new(-3.0, 3.0, 0.0),
        500.0,
    ));
    ids.push(add(
        &mut c,
        SoftBodySharedSettings::create_cube(5, 0.2),
        Vec3A::new(0.0, 6.0, 3.0),
        0.0,
    ));
    let mut chain = create_rod_chain();
    chain.optimize();
    ids.push(add(&mut c, chain, Vec3A::new(0.0, 5.0, -3.0), 0.0));
    // Boxes landing on the large cloth and on the cube, and a swept sphere shot at the ball.
    for position in [Vec3A::new(0.2, 4.0, 0.1), Vec3A::new(0.0, 7.5, 3.0)] {
        ids.push(c.create_box(
            position,
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::splat(0.15),
        ));
    }
    let mut bullet = BodyCreationSettings::new(
        Arc::new(crate::shape::SphereShape::new(0.1)),
        to_rvec3(Vec3A::new(-6.0, 3.0, 0.0)),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    bullet.motion_quality = crate::body::MotionQuality::LinearCast;
    bullet.linear_velocity = Vec3A::new(60.0, 0.0, 0.0);
    ids.push(c.create_body(&bullet, Activation::Activate));
    for i in 0..8 {
        ids.push(c.create_box(
            Vec3A::new(i as f32 - 4.0, 1.0 + 0.3 * i as f32, 5.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::splat(0.2),
        ));
    }
    (c, ids)
}

fn hash_scene(c: &Ctx, ids: &[BodyId]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for &id in ids {
        let b = c.body(id);
        b.position().to_array().map(|v| v.to_bits()).hash(&mut h);
        b.linear_velocity()
            .to_array()
            .map(f32::to_bits)
            .hash(&mut h);
        if let Some(soft) = b.soft_body() {
            for v in soft.vertices() {
                v.position.to_array().map(f32::to_bits).hash(&mut h);
                v.velocity.to_array().map(f32::to_bits).hash(&mut h);
            }
            for r in 0..soft.settings().rod_stretch_shear_constraints.len() {
                soft.rod_rotation(r)
                    .to_array()
                    .map(f32::to_bits)
                    .hash(&mut h);
            }
        }
        b.is_active().hash(&mut h);
    }
    h.finish()
}

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

#[test]
fn soft_bodies_step_bit_identically_on_one_and_on_eight_threads() {
    let run = |threads| {
        pool(threads).install(|| {
            let (mut c, ids) = mixed_scene();
            (0..120)
                .map(|_| {
                    c.simulate_single_step();
                    hash_scene(&c, &ids)
                })
                .collect::<Vec<_>>()
        })
    };
    let one = run(1);
    let eight = run(8);
    let first_difference = one.iter().zip(&eight).position(|(a, b)| a != b);
    assert_eq!(first_difference, None, "frames differ from this one on");
}

#[test]
fn soft_bodies_touching_rigid_bodies_step_without_growing_any_buffer() {
    pool(8).install(|| {
        let (mut c, _) = mixed_scene();
        let mut settings = *c.w.settings();
        // Awake, so the later steps do the same work as the warm-up ones.
        settings.allow_sleeping = false;
        c.w.set_settings(settings);
        c.simulate(3.0);
        let capacities = |c: &Ctx| (c.w.buffers.capacities(), c.w.contacts.capacities());
        let before = capacities(&c);
        c.simulate(1.0);
        assert_eq!(capacities(&c), before);
    });
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn soft_body_step_time_by_thread_count() {
    for threads in [1, 2, 4, 8, 16] {
        pool(threads).install(|| {
            let mut c = Ctx::default();
            let settings = Arc::new(create_cloth_pinned_at_corners(30));
            for i in 0..32 {
                let mut sb = SoftBodyCreationSettings::new(
                    settings.clone(),
                    to_rvec3(Vec3A::new((i % 8) as f32 * 4.0, 3.0, (i / 8) as f32 * 4.0)),
                    Quat::IDENTITY,
                    layers::MOVING,
                );
                sb.allow_sleeping = false;
                add_soft_body(&mut c, &sb);
            }
            c.simulate(0.5);
            let frames = 120;
            let start = Instant::now();
            for _ in 0..frames {
                c.simulate_single_step();
            }
            let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
            println!("{threads} threads: {ms:.2} ms per step (32 cloths of 900 vertices)");

            // One big cloth: only its constraint groups run in parallel.
            let mut c = Ctx::default();
            let mut sb = SoftBodyCreationSettings::new(
                Arc::new(create_cloth_pinned_at_corners(150)),
                RVec3::new(0.0, 3.0, 0.0),
                Quat::IDENTITY,
                layers::MOVING,
            );
            sb.allow_sleeping = false;
            add_soft_body(&mut c, &sb);
            c.simulate(0.5);
            let start = Instant::now();
            for _ in 0..frames {
                c.simulate_single_step();
            }
            let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
            println!("{threads} threads: {ms:.2} ms per step (1 cloth of 22500 vertices)");
        });
    }
}

#[test]
fn a_box_dropped_on_a_soft_cube_follows_the_reference_engine() {
    let mut c = Ctx::default();
    c.create_floor();
    let box_id = c.create_body(
        &BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::splat(0.25), 0.05)),
            RVec3::new(0.1, 2.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        ),
        Activation::Activate,
    );
    let mut sb = SoftBodyCreationSettings::new(
        Arc::new(SoftBodySharedSettings::create_cube(5, 0.25)),
        RVec3::new(0.0, 1.0, 0.0),
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.allow_sleeping = false;
    let id = add_soft_body(&mut c, &sb);
    // Values from a build of the reference engine: the cube bounces the box up, the box slides
    // off sideways.
    let expected = [
        (
            30,
            Vec3A::new(0.0283771, 0.4971752, 0.0014960),
            0.9795409,
            Vec3A::new(0.5616192, 0.9667317, 0.4801256),
            Vec3A::new(0.0924441, 1.1454779, 0.0007360),
            Vec3A::new(-0.3032744, 2.1067052, -0.2140217),
        ),
        (
            120,
            Vec3A::new(0.0347968, 0.569984, -0.1618111),
            0.9890575,
            Vec3A::new(0.2817586, 1.1399679, 0.3409196),
            Vec3A::new(-0.7479442, 1.0862268, -0.1212876),
            Vec3A::new(-0.8362878, -0.225238, -0.0558835),
        ),
    ];
    let mut step = 0;
    for (at, position, volume, corner, box_position, box_velocity) in expected {
        while step < at {
            c.simulate_single_step();
            step += 1;
        }
        let tolerance = if at == 30 { 1.0e-4 } else { 2.0e-3 };
        assert_vec_approx(c.position(id), position, tolerance);
        assert_approx(soft(&c, id).volume(), volume, tolerance);
        assert_vec_approx(vertex_position(&c, id, 124), corner, tolerance);
        assert_vec_approx(c.position(box_id), box_position, tolerance);
        assert_vec_approx(c.velocity(box_id), box_velocity, tolerance);
    }
}
