use luna_app::App;
use luna_logic::*;

#[test]
fn rng_is_xoshiro128_starstar() {
    let mut r = Rng {
        state: [1, 2, 3, 4],
    };
    let out: Vec<u32> = (0..3).map(|_| r.next_u32()).collect();
    assert_eq!(out, [11520, 0, 5927040]);
}

#[test]
fn seeds_expand_through_splitmix64() {
    assert_eq!(
        Rng::seeded(0).state,
        [0x7b1dcdaf, 0xe220a839, 0xa1b965f4, 0x6e789e6a]
    );
}

#[test]
fn the_logic_singleton_holds_a_seeded_rng_and_entities_get_their_own_streams() {
    let mut app = App::new();
    app.add_module(LogicModule).unwrap();
    let logic = app.registry.find_singleton(LOGIC).unwrap();
    assert_eq!(*app.registry.get::<Rng>(logic).unwrap(), Rng::seeded(0));

    let (a, b) = (app.registry.spawn_empty(), app.registry.spawn_empty());
    let mut ra = Rng::for_entity(7, a);
    assert_eq!(ra, Rng::for_entity(7, a));
    assert_ne!(ra, Rng::for_entity(7, b));
    assert_ne!(ra, Rng::for_entity(8, a));
    for _ in 0..1000 {
        let f = ra.next_f32();
        assert!((0.0..1.0).contains(&f));
        assert!(ra.below(6) < 6);
    }
}
