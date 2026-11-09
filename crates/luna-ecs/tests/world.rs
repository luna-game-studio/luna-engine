use luna_ecs::{Entity, World, component};

component! {
    pub struct Position { pub x: f32, pub y: f32 }
}
component! {
    pub struct Velocity { pub x: f32, pub y: f32 }
}
component! {
    pub struct Player {}
}

#[test]
fn spawned_entity_has_its_components() {
    let mut world = World::new();
    let e = world.spawn((Position { x: 1.0, y: 2.0 }, Velocity { x: 3.0, y: 4.0 }));
    assert!(world.contains(e));
    assert_eq!(world.get::<Position>(e), Some(&Position { x: 1.0, y: 2.0 }));
    assert_eq!(world.get::<Velocity>(e), Some(&Velocity { x: 3.0, y: 4.0 }));
    assert_eq!(world.get::<Player>(e), None);
}

#[test]
fn despawned_entity_is_gone_and_its_index_is_reused_with_new_generation() {
    let mut world = World::new();
    let a = world.spawn((Position { x: 1.0, y: 1.0 },));
    assert!(world.despawn(a));
    assert!(!world.contains(a));
    assert!(!world.despawn(a));
    assert_eq!(world.get::<Position>(a), None);

    let b = world.spawn((Position { x: 2.0, y: 2.0 },));
    assert_eq!(b.index(), a.index());
    assert_ne!(b.generation(), a.generation());
    assert!(!world.contains(a));
    assert_eq!(world.get::<Position>(b), Some(&Position { x: 2.0, y: 2.0 }));
}

#[test]
fn entity_bits_round_trip_and_zero_is_never_an_entity() {
    let mut world = World::new();
    let e = world.spawn((Player {},));
    assert_ne!(e.to_bits(), 0);
    assert_eq!(Entity::from_bits(e.to_bits()), Some(e));
    assert_eq!(Entity::from_bits(0), None);
    assert_eq!(e.generation(), 1);
}

#[test]
fn despawn_keeps_other_entities_in_the_same_table_intact() {
    let mut world = World::new();
    let a = world.spawn((Position { x: 1.0, y: 0.0 },));
    let b = world.spawn((Position { x: 2.0, y: 0.0 },));
    let c = world.spawn((Position { x: 3.0, y: 0.0 },));
    world.despawn(a);
    assert_eq!(world.get::<Position>(b).unwrap().x, 2.0);
    assert_eq!(world.get::<Position>(c).unwrap().x, 3.0);
}

#[test]
fn insert_and_remove_move_the_entity_between_tables() {
    let mut world = World::new();
    let e = world.spawn((Position { x: 1.0, y: 2.0 },));
    world.insert(e, (Velocity { x: 5.0, y: 6.0 },));
    assert_eq!(world.get::<Position>(e), Some(&Position { x: 1.0, y: 2.0 }));
    assert_eq!(world.get::<Velocity>(e), Some(&Velocity { x: 5.0, y: 6.0 }));

    world.insert(e, (Velocity { x: 7.0, y: 8.0 },));
    assert_eq!(world.get::<Velocity>(e), Some(&Velocity { x: 7.0, y: 8.0 }));

    assert!(world.remove::<Velocity>(e));
    assert_eq!(world.get::<Velocity>(e), None);
    assert_eq!(world.get::<Position>(e), Some(&Position { x: 1.0, y: 2.0 }));
    assert!(!world.remove::<Velocity>(e));
}

#[test]
fn get_mut_changes_the_stored_value() {
    let mut world = World::new();
    let e = world.spawn((Position { x: 1.0, y: 2.0 },));
    world.get_mut::<Position>(e).unwrap().x = 10.0;
    assert_eq!(world.get::<Position>(e).unwrap().x, 10.0);
}

#[test]
fn every_world_has_its_own_id_and_restore_keeps_it() {
    let (mut a, b) = (World::new(), World::new());
    assert_ne!(a.id(), b.id());
    let id = a.id();
    let saved = b.snapshot(false);
    a.restore(&saved).unwrap();
    assert_eq!(a.id(), id);
}

#[test]
fn moving_back_and_forth_between_the_same_tables_keeps_every_value() {
    let mut world = World::new();
    let es: Vec<Entity> = (0..4)
        .map(|i| {
            world.spawn((Position {
                x: i as f32,
                y: 0.0,
            },))
        })
        .collect();
    for round in 0..3 {
        for &e in &es {
            world.insert(e, (Player {},));
        }
        world.insert(es[round], (Velocity { x: 1.0, y: 1.0 },));
        for &e in &es {
            assert!(world.remove::<Player>(e));
        }
        world.remove::<Velocity>(es[round]);
    }
    for (i, &e) in es.iter().enumerate() {
        assert_eq!(
            world.get::<Position>(e),
            Some(&Position {
                x: i as f32,
                y: 0.0
            })
        );
        assert_eq!(world.get::<Player>(e), None);
        assert_eq!(world.get::<Velocity>(e), None);
    }
}

#[test]
fn an_entity_lists_the_components_it_has_in_id_order() {
    let mut world = World::new();
    let position = world.register::<Position>();
    let velocity = world.register::<Velocity>();
    let e = world.spawn((Velocity { x: 0.0, y: 0.0 }, Position { x: 0.0, y: 0.0 }));
    let mut both = vec![position, velocity];
    both.sort();
    assert_eq!(world.component_ids(e), &both[..]);
    world.despawn(e);
    assert!(world.component_ids(e).is_empty(), "a dead entity has none");
}
