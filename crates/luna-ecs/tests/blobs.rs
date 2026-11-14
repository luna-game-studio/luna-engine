use luna_ecs::{ChangeCursor, ChangeKind, Entity, Registry, component};

component! { pub struct Pos { pub x: f32 } }

fn read(registry: &Registry, cursor: &mut ChangeCursor) -> Vec<Entity> {
    registry
        .read_changes(cursor)
        .expect("the log reaches back")
        .to_vec()
}

#[test]
fn a_blob_name_registers_once() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let tip = registry.register_blob("ui::tooltip");
    assert_ne!(text, tip);
    assert_eq!(registry.register_blob("ui::text"), text);
    assert_eq!(registry.blob_id("ui::tooltip"), Some(tip));
    assert_eq!(registry.blob_id("ui::nope"), None);
    assert_eq!(registry.blob_name(text), Some("ui::text"));
}

#[test]
fn an_entity_holds_bytes_per_blob_name_without_changing_its_components() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let tip = registry.register_blob("ui::tooltip");
    let e = registry.spawn((Pos { x: 1.0 },));
    let other = registry.spawn((Pos { x: 2.0 },));
    assert_eq!(registry.blob(e, text), None);

    assert!(registry.set_blob(e, text, b"hello".to_vec()));
    assert!(registry.set_blob(e, tip, b"tip".to_vec()));
    assert!(registry.set_blob(e, text, b"hello, world".to_vec()));
    assert_eq!(registry.blob(e, text), Some(&b"hello, world"[..]));
    assert_eq!(registry.blob(e, tip), Some(&b"tip"[..]));
    assert_eq!(registry.blob(other, text), None);
    assert_eq!(registry.get::<Pos>(e), Some(&Pos { x: 1.0 }));
    let mut all: Vec<_> = registry.blobs_of(e).collect();
    all.sort();
    assert_eq!(all, vec![(text, &b"hello, world"[..]), (tip, &b"tip"[..])]);
}

#[test]
fn setting_a_blob_on_a_dead_entity_or_with_an_unknown_id_does_nothing() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let e = registry.spawn((Pos { x: 1.0 },));
    registry.despawn(e);
    assert!(!registry.set_blob(e, text, b"x".to_vec()));
    assert_eq!(registry.blob(e, text), None);

    let live = registry.spawn((Pos { x: 1.0 },));
    let mut other = Registry::new();
    other.register_blob("a");
    let unknown = other.register_blob("b");
    assert!(!registry.set_blob(live, unknown, b"x".to_vec()));
}

#[test]
fn a_blob_is_freed_with_its_entity_and_not_inherited_by_the_reused_index() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let e = registry.spawn((Pos { x: 1.0 },));
    registry.set_blob(e, text, vec![7; 1000]);
    registry.despawn(e);
    assert_eq!(registry.blob(e, text), None);
    assert_eq!(registry.blob_bytes(), 0);

    let reused = registry.spawn((Pos { x: 1.0 },));
    assert_eq!(reused.index(), e.index());
    assert_eq!(registry.blob(reused, text), None);
}

#[test]
fn a_blob_change_reader_sees_sets_and_despawns_of_its_blob_only() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let tip = registry.register_blob("ui::tooltip");
    let a = registry.spawn((Pos { x: 1.0 },));
    let b = registry.spawn((Pos { x: 2.0 },));
    registry.set_blob(a, text, b"before".to_vec());
    let mut cursor = registry.track_blob_changes(text);
    assert_eq!(read(&registry, &mut cursor), vec![]);

    registry.set_blob(b, text, b"b".to_vec());
    registry.set_blob(a, tip, b"tip".to_vec());
    registry.get_mut::<Pos>(a).unwrap().x = 3.0;
    assert_eq!(read(&registry, &mut cursor), vec![b]);

    registry.despawn(a);
    registry.despawn(b);
    let mut got = read(&registry, &mut cursor);
    got.sort();
    assert_eq!(got, vec![a, b]);
}

#[test]
fn commands_set_blobs_when_applied() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let mut cmds = registry.commands();
    let e = cmds.spawn((Pos { x: 1.0 },));
    cmds.set_blob(e, text, b"queued");
    assert_eq!(registry.blob(e, text), None);
    cmds.apply(&mut registry);
    assert_eq!(registry.blob(e, text), Some(&b"queued"[..]));
}

#[test]
fn removing_a_blob_drops_its_bytes_and_logs_the_removal() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let tip = registry.register_blob("ui::tooltip");
    let e = registry.spawn((Pos { x: 1.0 },));
    registry.set_blob(e, text, b"hello".to_vec());
    registry.set_blob(e, tip, b"tip".to_vec());
    let mut cursor = registry.track_blob_changes(text);

    assert!(registry.remove_blob(e, text));
    assert_eq!(registry.blob(e, text), None);
    assert_eq!(registry.blob(e, tip), Some(&b"tip"[..]));
    assert_eq!(read(&registry, &mut cursor), vec![e]);
    assert!(!registry.remove_blob(e, text), "nothing left to remove");
    assert_eq!(read(&registry, &mut cursor), vec![]);
}

#[test]
fn taking_a_blob_hands_back_its_allocation_and_logs_a_removal() {
    let mut registry = Registry::new();
    let text = registry.register_blob("ui::text");
    let tip = registry.register_blob("ui::tooltip");
    let e = registry.spawn((Pos { x: 1.0 },));
    registry.set_blob(e, text, b"hello".to_vec());
    registry.set_blob(e, tip, b"tip".to_vec());
    let held = registry.blob(e, text).unwrap().as_ptr();
    let mut cursor = registry.track_blob_changes(text);

    let taken = registry.take_blob(e, text).unwrap();
    assert_eq!(&taken[..], b"hello");
    assert_eq!(taken.as_ptr(), held, "the same bytes, not a copy");
    assert_eq!(registry.blob(e, text), None);
    assert_eq!(registry.blob(e, tip), Some(&b"tip"[..]));
    let logged: Vec<_> = registry.read_change_kinds(&mut cursor).unwrap().collect();
    assert_eq!(logged, vec![(e, ChangeKind::Removed)]);
    assert_eq!(registry.take_blob(e, text), None, "nothing left to take");
    assert_eq!(read(&registry, &mut cursor), vec![]);

    registry.set_blob(e, text, taken);
    assert_eq!(
        registry.blob(e, text).unwrap().as_ptr(),
        held,
        "set back as it is"
    );
}
