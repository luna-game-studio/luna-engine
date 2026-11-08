use luna_ecs::{Entity, World, component};

component! {
    pub struct Pos { pub x: f32, pub y: f32 }
}

component! {
    pub struct Target { pub entity: Option<Entity> }
}

component! {
    pub struct Cache { pub hits: u32 }
    flags: TRANSIENT
}

/// A World with components, a transient cache, a tree, symbols, a singleton, blobs and freed ids.
fn sample() -> (World, [Entity; 3]) {
    let mut w = World::new();
    w.intern("status.burning");
    let core = w.singleton("game.rules");
    w.insert(core, (Pos { x: 9.0, y: 9.0 },));
    let gone = w.spawn((Pos { x: 0.0, y: 0.0 },));
    let a = w.spawn((Pos { x: 1.0, y: 2.0 }, Cache { hits: 3 }));
    let b = w.spawn((Pos { x: 3.0, y: 4.0 }, Target { entity: Some(a) }));
    let c = w.spawn_empty();
    w.despawn(gone);
    w.attach(c, a, None).unwrap();
    let label = w.register_blob("game::label");
    w.set_blob(b, label, &b"bee"[..]);
    (w, [a, b, c])
}

#[test]
fn a_snapshot_restored_into_a_new_world_saves_the_same_bytes_and_keeps_ids() {
    let (mut w, [a, b, c]) = sample();
    let bytes = w.snapshot(false);

    let mut restored = World::new();
    restored.restore(&bytes).unwrap();
    assert_eq!(restored.snapshot(false), bytes);

    assert_eq!(restored.get::<Pos>(a), Some(&Pos { x: 1.0, y: 2.0 }));
    assert_eq!(restored.get::<Target>(b).unwrap().entity, Some(a));
    assert_eq!(
        restored.get::<Cache>(a),
        None,
        "transient components are not saved"
    );
    assert_eq!(restored.parent(c), Some(a));
    let label = restored.blob_id("game::label").unwrap();
    assert_eq!(restored.blob(b, label), Some(&b"bee"[..]));
    assert_eq!(
        restored.find_singleton("game.rules"),
        w.find_singleton("game.rules")
    );
    let names = |w: &World| {
        w.symbols()
            .map(|(s, n)| (s, n.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&restored), names(&w));
    assert_eq!(
        restored.spawn_empty(),
        w.spawn_empty(),
        "the free list is restored"
    );
}
