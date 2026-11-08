use luna_ecs::{Symbol, World};

#[test]
fn symbols_are_numbered_in_first_interned_order_and_interning_again_returns_the_same_id() {
    let mut world = World::new();
    let a = world.intern("jump");
    let b = world.intern("fire");
    assert_eq!(world.intern("jump"), a);
    assert!(a < b);
    assert_eq!(world.symbol_name(a), Some("jump"));
    assert_eq!(world.symbol_name(b), Some("fire"));
    assert_eq!(world.symbol("fire"), Some(b));
    assert_eq!(world.symbol("walk"), None);
    assert_eq!(world.symbol_name(Symbol(999)), None);
}

#[test]
fn a_dotted_symbol_links_to_its_parent_which_is_interned_first() {
    let mut world = World::new();
    let burning = world.intern("status.burning.hot");
    let mid = world.symbol("status.burning").unwrap();
    let top = world.symbol("status").unwrap();
    assert!(top < mid && mid < burning);
    assert_eq!(world.symbol_parent(burning), Some(mid));
    assert_eq!(world.symbol_parent(mid), Some(top));
    assert_eq!(world.symbol_parent(top), None);
}

#[test]
fn the_symbol_table_lists_every_name_in_id_order() {
    let mut world = World::new();
    world.intern("b");
    world.intern("a.x");
    let names: Vec<_> = world.symbols().map(|(s, n)| (s.0, n)).collect();
    assert_eq!(names, vec![(0, ""), (1, "b"), (2, "a"), (3, "a.x")]);
}

#[test]
fn symbol_zero_is_the_empty_name_so_a_zeroed_field_names_nothing() {
    let mut world = World::new();
    assert_eq!(world.symbol_name(Symbol(0)), Some(""));
    assert_eq!(world.intern(""), Symbol(0));
    assert_ne!(world.intern("jump"), Symbol(0));
}

#[test]
fn a_singleton_is_created_once_under_its_name_and_found_again() {
    let mut world = World::new();
    assert_eq!(world.find_singleton("luna.physics"), None);
    let physics = world.singleton("luna.physics");
    let ui = world.singleton("luna.ui");
    assert_ne!(physics, ui);
    assert!(world.contains(physics));
    assert_eq!(world.singleton("luna.physics"), physics);
    assert_eq!(world.find_singleton("luna.physics"), Some(physics));
    assert!(world.symbol("luna.physics").is_some());
    let named: Vec<_> = world.singletons().collect();
    assert_eq!(named, vec![("luna.physics", physics), ("luna.ui", ui)]);
}

#[test]
fn a_despawned_singleton_is_created_again_on_the_next_lookup() {
    let mut world = World::new();
    let old = world.singleton("game");
    world.despawn(old);
    assert_eq!(world.find_singleton("game"), None);
    let new = world.singleton("game");
    assert_ne!(new, old);
    assert!(world.contains(new));
}
