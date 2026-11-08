use luna_ecs::{ChangeCursor, Entity, World, component};

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }
component! { pub struct Tag {} }

fn read(world: &World, cursor: &mut ChangeCursor) -> Vec<Entity> {
    let mut v = world
        .read_changes(cursor)
        .expect("the log reaches back")
        .to_vec();
    v.sort();
    v.dedup();
    v
}

#[test]
fn a_change_reader_sees_inserts_writes_removals_and_despawns_of_its_component_only() {
    let mut world = World::new();
    let pos = world.register::<Pos>();
    let early = world.spawn((Pos { x: 0.0 },));
    let mut cursor = world.track_changes(pos);
    assert_eq!(read(&world, &mut cursor), vec![], "starts at the log's end");

    let a = world.spawn((Pos { x: 1.0 }, Vel { x: 1.0 }));
    let b = world.spawn((Vel { x: 2.0 },));
    assert_eq!(read(&world, &mut cursor), vec![a]);
    assert_eq!(read(&world, &mut cursor), vec![], "read once");

    world.get_mut::<Vel>(a).unwrap().x = 5.0;
    world.insert(b, (Tag {},));
    assert_eq!(read(&world, &mut cursor), vec![], "other components");

    world.get_mut::<Pos>(early).unwrap().x = 2.0;
    world.insert(b, (Pos { x: 3.0 },));
    assert_eq!(read(&world, &mut cursor), vec![early, b]);

    world.remove::<Pos>(early);
    world.despawn(a);
    world.despawn(b);
    assert_eq!(read(&world, &mut cursor), vec![early, a, b]);
}

#[test]
fn a_change_reader_sees_rows_handed_out_by_writing_queries_but_not_by_reading_ones() {
    let mut world = World::new();
    let pos = world.register::<Pos>();
    let still = world.spawn((Pos { x: 0.0 },));
    let moving: Vec<Entity> = (0..600)
        .map(|i| world.spawn((Pos { x: 0.0 }, Vel { x: i as f32 })))
        .collect();
    let mut cursor = world.track_changes(pos);

    world.query::<(&Pos, &Vel)>().for_each(&mut world, |_| {});
    assert_eq!(read(&world, &mut cursor), vec![]);

    world
        .query::<(&mut Pos, &Vel)>()
        .par_for_each(&mut world, |(mut p, v)| p.x += v.x);
    let mut expected = moving.clone();
    expected.sort();
    assert_eq!(read(&world, &mut cursor), expected);

    world
        .query::<(&mut Pos,)>()
        .changed::<Tag>()
        .for_each(&mut world, |_| {});
    assert_eq!(read(&world, &mut cursor), vec![], "no row matched");
    assert!(world.contains(still));
}

#[test]
fn a_reader_that_falls_behind_a_trimmed_log_is_told_to_rescan() {
    let mut world = World::new();
    let pos = world.register::<Pos>();
    let e = world.spawn((Pos { x: 0.0 },));
    let mut behind = world.track_changes(pos);
    for _ in 0..10_000 {
        world.get_mut::<Pos>(e).unwrap().x += 1.0;
    }
    assert!(world.read_changes(&mut behind).is_none());
    // The reader is now at the end and keeps up from there.
    world.get_mut::<Pos>(e).unwrap().x += 1.0;
    assert_eq!(read(&world, &mut behind), vec![e]);

    let mut fresh = world.track_changes(pos);
    world.get_mut::<Pos>(e).unwrap().x += 1.0;
    assert_eq!(read(&world, &mut fresh), vec![e]);
}
