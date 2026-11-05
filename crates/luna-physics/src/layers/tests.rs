use std::sync::Arc;

use super::*;

/// Object layers used by the tests (5 unused values so object and broadphase layer numbers differ).
pub(crate) mod layers {
    use super::ObjectLayer;
    pub const NON_MOVING: ObjectLayer = 5;
    pub const MOVING: ObjectLayer = 6;
    pub const MOVING2: ObjectLayer = 7;
    pub const HQ_DEBRIS: ObjectLayer = 8;
    pub const LQ_DEBRIS: ObjectLayer = 9;
    pub const SENSOR: ObjectLayer = 10;
    pub const NUM_LAYERS: u32 = 11;
}

pub(crate) mod bp_layers {
    use super::BroadPhaseLayer;
    pub const NON_MOVING: BroadPhaseLayer = BroadPhaseLayer(0);
    pub const MOVING: BroadPhaseLayer = BroadPhaseLayer(1);
    pub const MOVING2: BroadPhaseLayer = BroadPhaseLayer(2);
    pub const LQ_DEBRIS: BroadPhaseLayer = BroadPhaseLayer(3);
    pub const UNUSED: BroadPhaseLayer = BroadPhaseLayer(4);
    pub const SENSOR: BroadPhaseLayer = BroadPhaseLayer(5);
    pub const NUM_LAYERS: u32 = 6;
}

/// The layer setup the physics tests share: which object layers collide and where they live.
pub(crate) fn test_layer_setup() -> (
    BroadPhaseLayerInterfaceTable,
    ObjectVsBroadPhaseLayerFilterTable,
    ObjectLayerPairFilterTable,
) {
    use layers::*;
    let mut pairs = ObjectLayerPairFilterTable::new(NUM_LAYERS);
    for (a, b) in [
        (NON_MOVING, MOVING),
        (NON_MOVING, MOVING2),
        (NON_MOVING, HQ_DEBRIS),
        (NON_MOVING, LQ_DEBRIS),
        (MOVING, MOVING),
        (MOVING, HQ_DEBRIS),
        (MOVING, SENSOR),
        (MOVING2, MOVING2),
        (MOVING2, HQ_DEBRIS),
        (MOVING2, SENSOR),
    ] {
        pairs.enable_collision(a, b);
    }
    let mut bp = BroadPhaseLayerInterfaceTable::new(NUM_LAYERS, bp_layers::NUM_LAYERS);
    for l in 0..5 {
        bp.map_object_to_broad_phase_layer(l, bp_layers::UNUSED);
    }
    bp.map_object_to_broad_phase_layer(NON_MOVING, bp_layers::NON_MOVING);
    bp.map_object_to_broad_phase_layer(MOVING, bp_layers::MOVING);
    bp.map_object_to_broad_phase_layer(MOVING2, bp_layers::MOVING2);
    bp.map_object_to_broad_phase_layer(HQ_DEBRIS, bp_layers::MOVING);
    bp.map_object_to_broad_phase_layer(LQ_DEBRIS, bp_layers::LQ_DEBRIS);
    bp.map_object_to_broad_phase_layer(SENSOR, bp_layers::SENSOR);
    let obj_vs_bp =
        ObjectVsBroadPhaseLayerFilterTable::new(&bp, bp_layers::NUM_LAYERS, &pairs, NUM_LAYERS);
    (bp, obj_vs_bp, pairs)
}

#[test]
fn pair_table_and_derived_broad_phase_table_follow_enabled_pairs() {
    use layers::*;
    let mut f = ObjectLayerPairFilterTable::new(NUM_LAYERS);
    f.enable_collision(MOVING, NON_MOVING);
    f.enable_collision(MOVING, MOVING);
    f.enable_collision(MOVING, SENSOR);
    f.enable_collision(LQ_DEBRIS, NON_MOVING);
    f.enable_collision(HQ_DEBRIS, NON_MOVING);
    f.enable_collision(HQ_DEBRIS, MOVING);

    let expect = [
        (NON_MOVING, [false, true, true, true, false]),
        (MOVING, [true, true, true, false, true]),
        (HQ_DEBRIS, [true, true, false, false, false]),
        (LQ_DEBRIS, [true, false, false, false, false]),
        (SENSOR, [false, true, false, false, false]),
    ];
    let order = [NON_MOVING, MOVING, HQ_DEBRIS, LQ_DEBRIS, SENSOR];
    for (a, row) in expect {
        for (b, want) in order.iter().zip(row) {
            assert_eq!(f.should_collide(a, *b), want, "{a} vs {b}");
        }
    }

    let mut bp = BroadPhaseLayerInterfaceTable::new(NUM_LAYERS, 4);
    bp.map_object_to_broad_phase_layer(NON_MOVING, BroadPhaseLayer(0));
    bp.map_object_to_broad_phase_layer(MOVING, BroadPhaseLayer(1));
    bp.map_object_to_broad_phase_layer(HQ_DEBRIS, BroadPhaseLayer(1));
    bp.map_object_to_broad_phase_layer(LQ_DEBRIS, BroadPhaseLayer(2));
    bp.map_object_to_broad_phase_layer(SENSOR, BroadPhaseLayer(3));
    assert_eq!(bp.num_broad_phase_layers(), 4);
    assert_eq!(bp.broad_phase_layer(HQ_DEBRIS), BroadPhaseLayer(1));

    let obp = ObjectVsBroadPhaseLayerFilterTable::new(&bp, 4, &f, NUM_LAYERS);
    let expect = [
        (NON_MOVING, [false, true, true, false]),
        (MOVING, [true, true, false, true]),
        (HQ_DEBRIS, [true, true, false, false]),
        (LQ_DEBRIS, [true, false, false, false]),
        (SENSOR, [false, true, false, false]),
    ];
    for (a, row) in expect {
        for (b, want) in row.into_iter().enumerate() {
            assert_eq!(
                obp.should_collide(a, BroadPhaseLayer(b as u8)),
                want,
                "{a} vs bp {b}"
            );
        }
    }
}

#[test]
fn pair_table_enabling_one_pair_enables_exactly_that_pair_both_ways() {
    let n = 10;
    for (p1, p2) in [(0, 0), (9, 9), (1, 3), (3, 1), (5, 7), (7, 5)] {
        let mut f = ObjectLayerPairFilterTable::new(n);
        f.enable_collision(p1, p2);
        for i in 0..n as ObjectLayer {
            for j in 0..n as ObjectLayer {
                let want = (i == p1 && j == p2) || (i == p2 && j == p1);
                assert_eq!(f.should_collide(i, j), want);
            }
        }
        f.disable_collision(p2, p1);
        assert!(!f.should_collide(p1, p2));
    }
}

#[test]
fn mask_pair_filter_requires_group_in_other_mask_both_ways() {
    const DEFAULT: u32 = 1;
    const STATIC: u32 = 2;
    const DEBRIS: u32 = 4;
    const SENSOR: u32 = 8;
    const ALL: u32 = DEFAULT | STATIC | DEBRIS | SENSOR;
    let f = ObjectLayerPairFilterMask;
    let layer = ObjectLayerPairFilterMask::object_layer;
    let check = |a, b, want| {
        assert_eq!(f.should_collide(a, b), want);
        assert_eq!(f.should_collide(b, a), want);
    };
    check(layer(DEFAULT, ALL), layer(STATIC, ALL), true);
    check(layer(DEFAULT, STATIC), layer(STATIC, DEFAULT), true);
    check(layer(DEFAULT, DEFAULT), layer(STATIC, DEFAULT), false);
    check(layer(DEFAULT, STATIC), layer(STATIC, STATIC), false);
    check(layer(DEFAULT | DEBRIS, ALL), layer(STATIC, STATIC), false);
    assert_eq!(ObjectLayerPairFilterMask::group(layer(STATIC, ALL)), STATIC);
    assert_eq!(ObjectLayerPairFilterMask::mask(layer(STATIC, ALL)), ALL);

    let mut bp = BroadPhaseLayerInterfaceMask::new(4);
    bp.configure_layer(BroadPhaseLayer(0), DEFAULT, 0);
    bp.configure_layer(BroadPhaseLayer(1), STATIC, SENSOR);
    bp.configure_layer(BroadPhaseLayer(2), STATIC, 0);
    let mask_layer =
        |g| ObjectLayerPairFilterMask::object_layer(g, ObjectLayerPairFilterMask::MASK);
    assert_eq!(
        bp.broad_phase_layer(mask_layer(DEFAULT)),
        BroadPhaseLayer(0)
    );
    assert_eq!(bp.broad_phase_layer(mask_layer(ALL)), BroadPhaseLayer(0));
    assert_eq!(bp.broad_phase_layer(mask_layer(STATIC)), BroadPhaseLayer(1));
    assert_eq!(
        bp.broad_phase_layer(mask_layer(STATIC | SENSOR)),
        BroadPhaseLayer(2)
    );
    assert_eq!(bp.broad_phase_layer(mask_layer(DEBRIS)), BroadPhaseLayer(3));

    let obp = ObjectVsBroadPhaseLayerFilterMask::new(&bp);
    let expect = [
        (DEFAULT, [true, false, false, true]),
        (STATIC, [false, true, true, true]),
        (SENSOR, [false, false, false, true]),
    ];
    for (mask, row) in expect {
        for (l, want) in row.into_iter().enumerate() {
            assert_eq!(
                obp.should_collide(layer(ALL, mask), BroadPhaseLayer(l as u8)),
                want
            );
        }
    }
}

#[test]
fn group_without_sub_groups_does_not_collide_with_itself_but_with_other_groups() {
    let filter: Arc<dyn GroupFilter> = Arc::new(GroupFilterTable::new(0));
    let g1 = CollisionGroup::new(Some(filter.clone()), 0, 0);
    assert!(!g1.can_collide(&g1));
    let g2 = CollisionGroup::new(Some(filter), 1, 0);
    assert!(g1.can_collide(&g2));
    assert!(g2.can_collide(&g1));
}

#[test]
fn sub_groups_outside_the_table_collide_within_their_group() {
    let mut table = GroupFilterTable::new(2);
    table.disable_collision(0, 1);
    let filter: Arc<dyn GroupFilter> = Arc::new(table);
    let inside = CollisionGroup::new(Some(filter.clone()), 0, 0);
    let outside = CollisionGroup::new(Some(filter), 0, u32::MAX);
    assert!(inside.can_collide(&outside) && outside.can_collide(&inside));
    assert!(!outside.can_collide(&outside));
}

#[test]
fn group_filter_table_disables_sub_group_pairs_and_requires_same_filter() {
    let pairs = [(1, 2), (9, 5), (3, 7), (6, 1), (8, 1)];
    let mut t1 = GroupFilterTable::new(10);
    let mut t2 = GroupFilterTable::new(10);
    for (a, b) in pairs {
        t1.disable_collision(a, b);
        t2.disable_collision(a, b);
    }
    let f1: Arc<dyn GroupFilter> = Arc::new(t1);
    let f2: Arc<dyn GroupFilter> = Arc::new(t2);
    for i in 0..10 {
        for j in 0..10 {
            let g1 = CollisionGroup::new(Some(f1.clone()), 0, i);
            assert!(!g1.can_collide(&g1));

            let g2 = CollisionGroup::new(Some(f1.clone()), 0, j);
            let disabled = i == j || pairs.contains(&(i, j)) || pairs.contains(&(j, i));
            assert_eq!(g1.can_collide(&g2), !disabled);
            assert_eq!(g2.can_collide(&g1), !disabled);

            let g3 = CollisionGroup::new(Some(f1.clone()), 1, j);
            assert!(g1.can_collide(&g3) && g3.can_collide(&g1));

            let g4 = CollisionGroup::new(Some(f2.clone()), 0, j);
            assert!(!g1.can_collide(&g4) && !g4.can_collide(&g1));

            let g5 = CollisionGroup::new(Some(f2.clone()), 1, j);
            assert!(g1.can_collide(&g5) && g5.can_collide(&g1));
        }
    }
}

#[test]
fn groups_without_filter_always_collide_and_compare_by_filter_identity() {
    let none = CollisionGroup::default();
    assert!(none.can_collide(&none));
    assert_eq!(none.group_id, CollisionGroup::INVALID_GROUP);
    let filter: Arc<dyn GroupFilter> = Arc::new(GroupFilterTable::new(2));
    let a = CollisionGroup::new(Some(filter.clone()), 1, 1);
    assert_eq!(a, CollisionGroup::new(Some(filter), 1, 1));
    assert_ne!(
        a,
        CollisionGroup::new(Some(Arc::new(GroupFilterTable::new(2))), 1, 1)
    );
}

#[test]
fn default_and_specified_layer_filters() {
    let (_, obj_vs_bp, pairs) = test_layer_setup();
    let bp = DefaultBroadPhaseLayerFilter::new(&obj_vs_bp, layers::LQ_DEBRIS);
    assert!(bp.should_collide(bp_layers::NON_MOVING));
    assert!(!bp.should_collide(bp_layers::MOVING));
    let obj = DefaultObjectLayerFilter::new(&pairs, layers::SENSOR);
    assert!(obj.should_collide(layers::MOVING));
    assert!(!obj.should_collide(layers::NON_MOVING));
    assert!(SpecifiedObjectLayerFilter(layers::MOVING).should_collide(layers::MOVING));
    assert!(!SpecifiedObjectLayerFilter(layers::MOVING).should_collide(layers::MOVING2));
    assert!(SpecifiedBroadPhaseLayerFilter(bp_layers::SENSOR).should_collide(bp_layers::SENSOR));
    assert!(BroadPhaseLayerFilter::should_collide(
        &NoFilter,
        bp_layers::SENSOR
    ));
}
