use luna_ecs::{Access, ChangeKind, EcsError, Entity, Hierarchy, QueryDesc, World, component};

component! { pub struct Score { pub v: u32 } }

fn kids(world: &World, e: Entity) -> Vec<Entity> {
    world.children(e).collect()
}

#[test]
fn attached_children_keep_their_order_and_before_inserts_in_front_of_a_sibling() {
    let mut world = World::new();
    let root = world.spawn_empty();
    let [a, b, c] = [(); 3].map(|_| world.spawn_empty());
    world.attach(a, root, None).unwrap();
    world.attach(c, root, None).unwrap();
    world.attach(b, root, Some(c)).unwrap();
    assert_eq!(kids(&world, root), [a, b, c]);
    assert_eq!(world.parent(b), Some(root));
    assert_eq!(world.parent(root), None);
}

/// root -> [a -> [a1, a2 -> [a21]], b]
fn tree(world: &mut World) -> [Entity; 6] {
    let [root, a, a1, a2, a21, b] = [(); 6].map(|_| world.spawn_empty());
    world.attach(a, root, None).unwrap();
    world.attach(b, root, None).unwrap();
    world.attach(a1, a, None).unwrap();
    world.attach(a2, a, None).unwrap();
    world.attach(a21, a2, None).unwrap();
    [root, a, a1, a2, a21, b]
}

#[test]
fn raw_writes_cannot_change_the_hierarchy() {
    let mut world = World::new();
    let [root, a, ..] = tree(&mut world);
    let id = world.component_id::<Hierarchy>().unwrap();
    let zeros = [0u8; 40];
    assert!(matches!(
        world.insert_raw(a, &[(id, &zeros)]),
        Err(EcsError::ManagedWrite(_))
    ));
    assert!(matches!(
        world.spawn_raw(&[(id, &zeros)]),
        Err(EcsError::ManagedWrite(_))
    ));
    assert!(!world.remove_raw(a, id));
    assert!(!world.remove::<Hierarchy>(a));
    assert_eq!(world.parent(a), Some(root));
}

#[test]
fn descendants_walk_the_subtree_in_pre_order_and_ancestors_walk_up_to_the_root() {
    let mut world = World::new();
    let [root, a, a1, a2, a21, b] = tree(&mut world);
    assert_eq!(
        world.descendants(root).collect::<Vec<_>>(),
        [a, a1, a2, a21, b]
    );
    assert_eq!(world.descendants(a2).collect::<Vec<_>>(), [a21]);
    assert_eq!(world.descendants(b).count(), 0);
    assert_eq!(world.ancestors(a21).collect::<Vec<_>>(), [a2, a, root]);
}

#[test]
fn detach_takes_a_subtree_out_and_closes_the_gap_between_its_siblings() {
    let mut world = World::new();
    let [root, a, a1, a2, a21, b] = tree(&mut world);
    world.detach(a).unwrap();
    assert_eq!(kids(&world, root), [b]);
    assert_eq!(world.parent(a), None);
    assert_eq!(world.descendants(a).collect::<Vec<_>>(), [a1, a2, a21]);
    world.detach(a1).unwrap();
    assert_eq!(kids(&world, a), [a2]);
    world.detach(root).unwrap();
}

#[test]
fn attaching_a_child_elsewhere_moves_it_with_its_subtree() {
    let mut world = World::new();
    let [root, a, a1, a2, a21, b] = tree(&mut world);
    world.attach(a2, b, None).unwrap();
    assert_eq!(kids(&world, a), [a1]);
    assert_eq!(kids(&world, b), [a2]);
    assert_eq!(world.ancestors(a21).collect::<Vec<_>>(), [a2, b, root]);
}

#[test]
fn move_before_reorders_siblings_and_moves_across_parents() {
    let mut world = World::new();
    let [root, a, a1, a2, _, b] = tree(&mut world);
    world.move_before(b, a).unwrap();
    assert_eq!(kids(&world, root), [b, a]);
    world.move_before(a2, a1).unwrap();
    assert_eq!(kids(&world, a), [a2, a1]);
    world.move_before(b, a1).unwrap();
    assert_eq!(kids(&world, a), [a2, b, a1]);
    assert_eq!(kids(&world, root), [a]);
}

#[test]
fn edits_that_would_break_the_tree_are_refused_and_change_nothing() {
    let mut world = World::new();
    let [root, a, a1, a2, a21, b] = tree(&mut world);
    let invalid = |r| matches!(r, Err(EcsError::InvalidLink(_)));
    assert!(invalid(world.attach(a, a21, None)));
    assert!(invalid(world.attach(a, a, None)));
    assert!(invalid(world.attach(b, root, Some(a1))));
    assert!(invalid(world.attach(b, root, Some(b))));
    assert!(invalid(world.move_before(a, root)));
    let dead = world.spawn_empty();
    world.despawn(dead);
    assert_eq!(
        world.attach(dead, root, None),
        Err(EcsError::DeadEntity(dead))
    );
    assert_eq!(world.attach(b, dead, None), Err(EcsError::DeadEntity(dead)));
    assert_eq!(world.detach(dead), Err(EcsError::DeadEntity(dead)));
    assert_eq!(
        world.descendants(root).collect::<Vec<_>>(),
        [a, a1, a2, a21, b]
    );
}

#[test]
fn despawning_a_parent_despawns_its_subtree_in_pre_order_with_blobs() {
    let mut world = World::new();
    let [root, a, a1, a2, a21, b] = tree(&mut world);
    let text = world.register_blob("ui::text");
    for e in [a, a21] {
        world.set_blob(e, text, b"hi".to_vec());
    }
    let mut cursor = world.track_changes(world.component_id::<Hierarchy>().unwrap());
    let mut blobs = world.track_blob_changes(text);

    assert!(world.despawn(a));
    for e in [a, a1, a2, a21] {
        assert!(!world.contains(e));
    }
    assert_eq!(world.blob_bytes(), 0);
    assert_eq!(world.read_changes(&mut blobs).unwrap(), [a, a21]);
    assert_eq!(kids(&world, root), [b]);
    let despawned: Vec<Entity> = world
        .read_change_kinds(&mut cursor)
        .unwrap()
        .filter(|&(_, k)| k == ChangeKind::Despawned)
        .map(|(e, _)| e)
        .collect();
    assert_eq!(despawned, [a, a1, a2, a21]);
}

#[test]
fn despawning_after_detaching_the_children_keeps_them() {
    let mut world = World::new();
    let [_, a, a1, a2, a21, _] = tree(&mut world);
    world.detach(a2).unwrap();
    world.despawn(a);
    assert!(!world.contains(a1));
    assert!(world.contains(a2) && world.contains(a21));
    assert_eq!(world.parent(a21), Some(a2));
}

#[test]
fn a_query_cannot_write_the_hierarchy() {
    let mut world = World::new();
    let id = world.component_id::<Hierarchy>().unwrap();
    let write = QueryDesc {
        terms: vec![Access::Write(id)],
        ..Default::default()
    };
    assert!(matches!(
        world.query_dynamic(write),
        Err(EcsError::ManagedWrite(_))
    ));
    tree(&mut world);
    let read = QueryDesc {
        terms: vec![Access::Entity, Access::Read(id)],
        ..Default::default()
    };
    assert_eq!(world.query_dynamic(read).unwrap().count(&mut world), 6);
}

#[test]
#[should_panic(expected = "managed")]
fn a_typed_query_writing_the_hierarchy_panics() {
    let mut world = World::new();
    world.query::<(&mut Hierarchy,)>();
}

#[test]
fn commands_attach_and_detach_when_applied() {
    let mut world = World::new();
    let root = world.spawn_empty();
    let mut cmds = world.commands();
    let a = cmds.spawn_empty();
    let b = cmds.spawn_empty();
    cmds.attach(b, root, None);
    cmds.attach(a, root, Some(b));
    cmds.detach(b);
    cmds.apply(&mut world);
    assert_eq!(kids(&world, root), [a]);
}

#[test]
fn entities_spawned_under_parents_are_linked_last_as_attach_links_them() {
    let mut world = World::new();
    let [root, a, a1, a2, _, b] = tree(&mut world);
    let leaf = world.spawn_empty();
    let id = world.register::<Score>();
    let links = world.component_id::<Hierarchy>().unwrap();
    let mut cursor = world.track_changes(links);
    let bytes = 7u32.to_ne_bytes();
    let spawned = world
        .spawn_raw_under(&[(id, &bytes)], &[a, leaf, a])
        .unwrap();
    assert_eq!(kids(&world, a), [a1, a2, spawned[0], spawned[2]]);
    assert_eq!(kids(&world, leaf), [spawned[1]]);
    assert_eq!(kids(&world, root), [a, b]);
    assert!(
        spawned
            .iter()
            .all(|&e| world.get::<Score>(e).map(|s| s.v) == Some(7))
    );
    let changed = world.read_changes(&mut cursor).unwrap();
    assert!(
        spawned
            .iter()
            .chain([&a, &leaf])
            .all(|e| changed.contains(e))
    );
    let dead = world.spawn_empty();
    world.despawn(dead);
    assert!(matches!(
        world.spawn_raw_under(&[(id, &bytes)], &[dead]),
        Err(EcsError::DeadEntity(_))
    ));
}
