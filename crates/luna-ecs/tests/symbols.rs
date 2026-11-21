use luna_ecs::{Registry, Symbol};

#[test]
fn symbols_are_numbered_in_first_interned_order_and_interning_again_returns_the_same_id() {
    let mut registry = Registry::new();
    let a = registry.intern("jump");
    let b = registry.intern("fire");
    assert_eq!(registry.intern("jump"), a);
    assert!(a < b);
    assert_eq!(registry.symbol_name(a), Some("jump"));
    assert_eq!(registry.symbol_name(b), Some("fire"));
    assert_eq!(registry.symbol("fire"), Some(b));
    assert_eq!(registry.symbol("walk"), None);
    assert_eq!(registry.symbol_name(Symbol(999)), None);
}

#[test]
fn a_dotted_symbol_links_to_its_parent_which_is_interned_first() {
    let mut registry = Registry::new();
    let burning = registry.intern("status.burning.hot");
    let mid = registry.symbol("status.burning").unwrap();
    let top = registry.symbol("status").unwrap();
    assert!(top < mid && mid < burning);
    assert_eq!(registry.symbol_parent(burning), Some(mid));
    assert_eq!(registry.symbol_parent(mid), Some(top));
    assert_eq!(registry.symbol_parent(top), None);
}

#[test]
fn the_symbol_table_lists_every_name_in_id_order() {
    let mut registry = Registry::new();
    registry.intern("b");
    registry.intern("a.x");
    let names: Vec<_> = registry.symbols().map(|(s, n)| (s.0, n)).collect();
    assert_eq!(names, vec![(0, ""), (1, "b"), (2, "a"), (3, "a.x")]);
}

#[test]
fn symbol_zero_is_the_empty_name_so_a_zeroed_field_names_nothing() {
    let mut registry = Registry::new();
    assert_eq!(registry.symbol_name(Symbol(0)), Some(""));
    assert_eq!(registry.intern(""), Symbol(0));
    assert_ne!(registry.intern("jump"), Symbol(0));
}

#[test]
fn a_singleton_is_created_once_under_its_name_and_found_again() {
    let mut registry = Registry::new();
    assert_eq!(registry.find_singleton("luna.physics"), None);
    let physics = registry.singleton("luna.physics");
    let ui = registry.singleton("luna.ui");
    assert_ne!(physics, ui);
    assert!(registry.contains(physics));
    assert_eq!(registry.singleton("luna.physics"), physics);
    assert_eq!(registry.find_singleton("luna.physics"), Some(physics));
    assert!(registry.symbol("luna.physics").is_some());
    let named: Vec<_> = registry.singletons().collect();
    assert_eq!(named, vec![("luna.physics", physics), ("luna.ui", ui)]);
}

#[test]
fn a_despawned_singleton_is_created_again_on_the_next_lookup() {
    let mut registry = Registry::new();
    let old = registry.singleton("game");
    registry.despawn(old);
    assert_eq!(registry.find_singleton("game"), None);
    let new = registry.singleton("game");
    assert_ne!(new, old);
    assert!(registry.contains(new));
}

#[test]
fn interning_a_name_adds_the_size_it_was_said_to_add_parents_included() {
    let mut registry = Registry::new();
    registry.intern("status");
    let before = registry.names_size();
    let name = "status.burning.hot";
    // `status.burning` and `status.burning.hot` are new; `status` is not.
    let said = registry.intern_size(name);
    assert_eq!(
        said,
        luna_ecs::name_size("status.burning") + luna_ecs::name_size(name)
    );
    registry.intern(name);
    assert_eq!(registry.names_size() - before, said);
    assert_eq!(registry.intern_size(name), 0);
    assert!(luna_ecs::name_size(name) > 2 * name.len());
}

#[test]
fn a_new_blob_name_adds_its_size() {
    let mut registry = Registry::new();
    let before = registry.names_size();
    registry.register_blob("game::save");
    assert_eq!(
        registry.names_size() - before,
        luna_ecs::name_size("game::save")
    );
}
