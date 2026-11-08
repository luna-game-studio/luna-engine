use luna_ecs::{ChangeCursor, Entity, World, component};

component! { pub struct Pos { pub x: f32 } }

fn read(world: &World, cursor: &mut ChangeCursor) -> Vec<Entity> {
    world
        .read_changes(cursor)
        .expect("the log reaches back")
        .to_vec()
}

#[test]
fn a_blob_name_registers_once() {
    let mut world = World::new();
    let text = world.register_blob("ui::text");
    let tip = world.register_blob("ui::tooltip");
    assert_ne!(text, tip);
    assert_eq!(world.register_blob("ui::text"), text);
    assert_eq!(world.blob_id("ui::tooltip"), Some(tip));
    assert_eq!(world.blob_id("ui::nope"), None);
    assert_eq!(world.blob_name(text), Some("ui::text"));
}

#[test]
fn an_entity_holds_bytes_per_blob_name_without_changing_its_components() {
    let mut world = World::new();
    let text = world.register_blob("ui::text");
    let tip = world.register_blob("ui::tooltip");
    let e = world.spawn((Pos { x: 1.0 },));
    let other = world.spawn((Pos { x: 2.0 },));
    assert_eq!(world.blob(e, text), None);

    assert!(world.set_blob(e, text, b"hello".to_vec()));
    assert!(world.set_blob(e, tip, b"tip".to_vec()));
    assert!(world.set_blob(e, text, b"hello, world".to_vec()));
    assert_eq!(world.blob(e, text), Some(&b"hello, world"[..]));
    assert_eq!(world.blob(e, tip), Some(&b"tip"[..]));
    assert_eq!(world.blob(other, text), None);
    assert_eq!(world.get::<Pos>(e), Some(&Pos { x: 1.0 }));
    let mut all: Vec<_> = world.blobs_of(e).collect();
    all.sort();
    assert_eq!(all, vec![(text, &b"hello, world"[..]), (tip, &b"tip"[..])]);
}

#[test]
fn setting_a_blob_on_a_dead_entity_or_with_an_unknown_id_does_nothing() {
    let mut world = World::new();
    let text = world.register_blob("ui::text");
    let e = world.spawn((Pos { x: 1.0 },));
    world.despawn(e);
    assert!(!world.set_blob(e, text, b"x".to_vec()));
    assert_eq!(world.blob(e, text), None);

    let live = world.spawn((Pos { x: 1.0 },));
    let mut other = World::new();
    other.register_blob("a");
    let unknown = other.register_blob("b");
    assert!(!world.set_blob(live, unknown, b"x".to_vec()));
}

#[test]
fn a_blob_is_freed_with_its_entity_and_not_inherited_by_the_reused_index() {
    let mut world = World::new();
    let text = world.register_blob("ui::text");
    let e = world.spawn((Pos { x: 1.0 },));
    world.set_blob(e, text, vec![7; 1000]);
    world.despawn(e);
    assert_eq!(world.blob(e, text), None);
    assert_eq!(world.blob_bytes(), 0);

    let reused = world.spawn((Pos { x: 1.0 },));
    assert_eq!(reused.index(), e.index());
    assert_eq!(world.blob(reused, text), None);
}

#[test]
fn a_blob_change_reader_sees_sets_and_despawns_of_its_blob_only() {
    let mut world = World::new();
    let text = world.register_blob("ui::text");
    let tip = world.register_blob("ui::tooltip");
    let a = world.spawn((Pos { x: 1.0 },));
    let b = world.spawn((Pos { x: 2.0 },));
    world.set_blob(a, text, b"before".to_vec());
    let mut cursor = world.track_blob_changes(text);
    assert_eq!(read(&world, &mut cursor), vec![]);

    world.set_blob(b, text, b"b".to_vec());
    world.set_blob(a, tip, b"tip".to_vec());
    world.get_mut::<Pos>(a).unwrap().x = 3.0;
    assert_eq!(read(&world, &mut cursor), vec![b]);

    world.despawn(a);
    world.despawn(b);
    let mut got = read(&world, &mut cursor);
    got.sort();
    assert_eq!(got, vec![a, b]);
}

#[test]
fn commands_set_blobs_when_applied() {
    let mut world = World::new();
    let text = world.register_blob("ui::text");
    let mut cmds = world.commands();
    let e = cmds.spawn((Pos { x: 1.0 },));
    cmds.set_blob(e, text, b"queued");
    assert_eq!(world.blob(e, text), None);
    cmds.apply(&mut world);
    assert_eq!(world.blob(e, text), Some(&b"queued"[..]));
}

#[test]
fn removing_a_blob_drops_its_bytes_and_logs_the_removal() {
    let mut world = World::new();
    let text = world.register_blob("ui::text");
    let tip = world.register_blob("ui::tooltip");
    let e = world.spawn((Pos { x: 1.0 },));
    world.set_blob(e, text, b"hello".to_vec());
    world.set_blob(e, tip, b"tip".to_vec());
    let mut cursor = world.track_blob_changes(text);

    assert!(world.remove_blob(e, text));
    assert_eq!(world.blob(e, text), None);
    assert_eq!(world.blob(e, tip), Some(&b"tip"[..]));
    assert_eq!(read(&world, &mut cursor), vec![e]);
    assert!(!world.remove_blob(e, text), "nothing left to remove");
    assert_eq!(read(&world, &mut cursor), vec![]);
}
