use luna_ecs::{ChangeCursor, Entity, Registry, component};

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }
component! { pub struct Tag {} }

fn read(registry: &Registry, cursor: &mut ChangeCursor) -> Vec<Entity> {
    let mut v = registry
        .read_changes(cursor)
        .expect("the log reaches back")
        .to_vec();
    v.sort();
    v.dedup();
    v
}

#[test]
fn a_change_reader_sees_inserts_writes_removals_and_despawns_of_its_component_only() {
    let mut registry = Registry::new();
    let pos = registry.register::<Pos>();
    let early = registry.spawn((Pos { x: 0.0 },));
    let mut cursor = registry.track_changes(pos);
    assert_eq!(
        read(&registry, &mut cursor),
        vec![],
        "starts at the log's end"
    );

    let a = registry.spawn((Pos { x: 1.0 }, Vel { x: 1.0 }));
    let b = registry.spawn((Vel { x: 2.0 },));
    assert_eq!(read(&registry, &mut cursor), vec![a]);
    assert_eq!(read(&registry, &mut cursor), vec![], "read once");

    registry.get_mut::<Vel>(a).unwrap().x = 5.0;
    registry.insert(b, (Tag {},));
    assert_eq!(read(&registry, &mut cursor), vec![], "other components");

    registry.get_mut::<Pos>(early).unwrap().x = 2.0;
    registry.insert(b, (Pos { x: 3.0 },));
    assert_eq!(read(&registry, &mut cursor), vec![early, b]);

    registry.remove::<Pos>(early);
    registry.despawn(a);
    registry.despawn(b);
    assert_eq!(read(&registry, &mut cursor), vec![early, a, b]);
}

#[test]
fn a_change_reader_sees_rows_handed_out_by_writing_queries_but_not_by_reading_ones() {
    let mut registry = Registry::new();
    let pos = registry.register::<Pos>();
    let still = registry.spawn((Pos { x: 0.0 },));
    let moving: Vec<Entity> = (0..600)
        .map(|i| registry.spawn((Pos { x: 0.0 }, Vel { x: i as f32 })))
        .collect();
    let mut cursor = registry.track_changes(pos);

    registry
        .query::<(&Pos, &Vel)>()
        .for_each(&mut registry, |_| {});
    assert_eq!(read(&registry, &mut cursor), vec![]);

    registry
        .query::<(&mut Pos, &Vel)>()
        .par_for_each(&mut registry, |(mut p, v)| p.x += v.x);
    let mut expected = moving.clone();
    expected.sort();
    assert_eq!(read(&registry, &mut cursor), expected);

    registry
        .query::<(&mut Pos,)>()
        .changed::<Tag>()
        .for_each(&mut registry, |_| {});
    assert_eq!(read(&registry, &mut cursor), vec![], "no row matched");
    assert!(registry.contains(still));
}

#[test]
fn a_reader_that_falls_behind_a_trimmed_log_is_told_to_rescan() {
    let mut registry = Registry::new();
    let pos = registry.register::<Pos>();
    let e = registry.spawn((Pos { x: 0.0 },));
    let mut behind = registry.track_changes(pos);
    for _ in 0..10_000 {
        registry.get_mut::<Pos>(e).unwrap().x += 1.0;
    }
    assert!(registry.read_changes(&mut behind).is_none());
    // The reader is now at the end and keeps up from there.
    registry.get_mut::<Pos>(e).unwrap().x += 1.0;
    assert_eq!(read(&registry, &mut behind), vec![e]);

    let mut fresh = registry.track_changes(pos);
    registry.get_mut::<Pos>(e).unwrap().x += 1.0;
    assert_eq!(read(&registry, &mut fresh), vec![e]);
}
