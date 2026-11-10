use luna_ecs::{Access, ChangeKind, EcsError, Entity, Hierarchy, QueryDesc, Registry, component};

component! { pub struct Score { pub v: u32 } }

fn kids(registry: &Registry, e: Entity) -> Vec<Entity> {
    registry.children(e).collect()
}

#[test]
fn attached_children_keep_their_order_and_before_inserts_in_front_of_a_sibling() {
    let mut registry = Registry::new();
    let root = registry.spawn_empty();
    let [a, b, c] = [(); 3].map(|_| registry.spawn_empty());
    registry.attach(a, root, None).unwrap();
    registry.attach(c, root, None).unwrap();
    registry.attach(b, root, Some(c)).unwrap();
    assert_eq!(kids(&registry, root), [a, b, c]);
    assert_eq!(registry.parent(b), Some(root));
    assert_eq!(registry.parent(root), None);
}

/// root -> [a -> [a1, a2 -> [a21]], b]
fn tree(registry: &mut Registry) -> [Entity; 6] {
    let [root, a, a1, a2, a21, b] = [(); 6].map(|_| registry.spawn_empty());
    registry.attach(a, root, None).unwrap();
    registry.attach(b, root, None).unwrap();
    registry.attach(a1, a, None).unwrap();
    registry.attach(a2, a, None).unwrap();
    registry.attach(a21, a2, None).unwrap();
    [root, a, a1, a2, a21, b]
}

#[test]
fn raw_writes_cannot_change_the_hierarchy() {
    let mut registry = Registry::new();
    let [root, a, ..] = tree(&mut registry);
    let id = registry.component_id::<Hierarchy>().unwrap();
    let zeros = [0u8; 40];
    assert!(matches!(
        registry.insert_raw(a, &[(id, &zeros)]),
        Err(EcsError::ManagedWrite(_))
    ));
    assert!(matches!(
        registry.spawn_raw(&[(id, &zeros)]),
        Err(EcsError::ManagedWrite(_))
    ));
    assert!(!registry.remove_raw(a, id));
    assert!(!registry.remove::<Hierarchy>(a));
    assert_eq!(registry.parent(a), Some(root));
}

#[test]
fn descendants_walk_the_subtree_in_pre_order_and_ancestors_walk_up_to_the_root() {
    let mut registry = Registry::new();
    let [root, a, a1, a2, a21, b] = tree(&mut registry);
    assert_eq!(
        registry.descendants(root).collect::<Vec<_>>(),
        [a, a1, a2, a21, b]
    );
    assert_eq!(registry.descendants(a2).collect::<Vec<_>>(), [a21]);
    assert_eq!(registry.descendants(b).count(), 0);
    assert_eq!(registry.ancestors(a21).collect::<Vec<_>>(), [a2, a, root]);
}

#[test]
fn detach_takes_a_subtree_out_and_closes_the_gap_between_its_siblings() {
    let mut registry = Registry::new();
    let [root, a, a1, a2, a21, b] = tree(&mut registry);
    registry.detach(a).unwrap();
    assert_eq!(kids(&registry, root), [b]);
    assert_eq!(registry.parent(a), None);
    assert_eq!(registry.descendants(a).collect::<Vec<_>>(), [a1, a2, a21]);
    registry.detach(a1).unwrap();
    assert_eq!(kids(&registry, a), [a2]);
    registry.detach(root).unwrap();
}

#[test]
fn attaching_a_child_elsewhere_moves_it_with_its_subtree() {
    let mut registry = Registry::new();
    let [root, a, a1, a2, a21, b] = tree(&mut registry);
    registry.attach(a2, b, None).unwrap();
    assert_eq!(kids(&registry, a), [a1]);
    assert_eq!(kids(&registry, b), [a2]);
    assert_eq!(registry.ancestors(a21).collect::<Vec<_>>(), [a2, b, root]);
}

#[test]
fn move_before_reorders_siblings_and_moves_across_parents() {
    let mut registry = Registry::new();
    let [root, a, a1, a2, _, b] = tree(&mut registry);
    registry.move_before(b, a).unwrap();
    assert_eq!(kids(&registry, root), [b, a]);
    registry.move_before(a2, a1).unwrap();
    assert_eq!(kids(&registry, a), [a2, a1]);
    registry.move_before(b, a1).unwrap();
    assert_eq!(kids(&registry, a), [a2, b, a1]);
    assert_eq!(kids(&registry, root), [a]);
}

#[test]
fn edits_that_would_break_the_tree_are_refused_and_change_nothing() {
    let mut registry = Registry::new();
    let [root, a, a1, a2, a21, b] = tree(&mut registry);
    let invalid = |r| matches!(r, Err(EcsError::InvalidLink(_)));
    assert!(invalid(registry.attach(a, a21, None)));
    assert!(invalid(registry.attach(a, a, None)));
    assert!(invalid(registry.attach(b, root, Some(a1))));
    assert!(invalid(registry.attach(b, root, Some(b))));
    assert!(invalid(registry.move_before(a, root)));
    let dead = registry.spawn_empty();
    registry.despawn(dead);
    assert_eq!(
        registry.attach(dead, root, None),
        Err(EcsError::DeadEntity(dead))
    );
    assert_eq!(
        registry.attach(b, dead, None),
        Err(EcsError::DeadEntity(dead))
    );
    assert_eq!(registry.detach(dead), Err(EcsError::DeadEntity(dead)));
    assert_eq!(
        registry.descendants(root).collect::<Vec<_>>(),
        [a, a1, a2, a21, b]
    );
}

#[test]
fn despawning_a_parent_despawns_its_subtree_in_pre_order_with_blobs() {
    let mut registry = Registry::new();
    let [root, a, a1, a2, a21, b] = tree(&mut registry);
    let text = registry.register_blob("ui::text");
    for e in [a, a21] {
        registry.set_blob(e, text, b"hi".to_vec());
    }
    let mut cursor = registry.track_changes(registry.component_id::<Hierarchy>().unwrap());
    let mut blobs = registry.track_blob_changes(text);

    assert!(registry.despawn(a));
    for e in [a, a1, a2, a21] {
        assert!(!registry.contains(e));
    }
    assert_eq!(registry.blob_bytes(), 0);
    assert_eq!(registry.read_changes(&mut blobs).unwrap(), [a, a21]);
    assert_eq!(kids(&registry, root), [b]);
    let despawned: Vec<Entity> = registry
        .read_change_kinds(&mut cursor)
        .unwrap()
        .filter(|&(_, k)| k == ChangeKind::Despawned)
        .map(|(e, _)| e)
        .collect();
    assert_eq!(despawned, [a, a1, a2, a21]);
}

#[test]
fn despawning_after_detaching_the_children_keeps_them() {
    let mut registry = Registry::new();
    let [_, a, a1, a2, a21, _] = tree(&mut registry);
    registry.detach(a2).unwrap();
    registry.despawn(a);
    assert!(!registry.contains(a1));
    assert!(registry.contains(a2) && registry.contains(a21));
    assert_eq!(registry.parent(a21), Some(a2));
}

#[test]
fn a_query_cannot_write_the_hierarchy() {
    let mut registry = Registry::new();
    let id = registry.component_id::<Hierarchy>().unwrap();
    let write = QueryDesc {
        terms: vec![Access::Write(id)],
        ..Default::default()
    };
    assert!(matches!(
        registry.query_dynamic(write),
        Err(EcsError::ManagedWrite(_))
    ));
    tree(&mut registry);
    let read = QueryDesc {
        terms: vec![Access::Entity, Access::Read(id)],
        ..Default::default()
    };
    assert_eq!(
        registry.query_dynamic(read).unwrap().count(&mut registry),
        6
    );
}

#[test]
#[should_panic(expected = "managed")]
fn a_typed_query_writing_the_hierarchy_panics() {
    let mut registry = Registry::new();
    registry.query::<(&mut Hierarchy,)>();
}

#[test]
fn commands_attach_and_detach_when_applied() {
    let mut registry = Registry::new();
    let root = registry.spawn_empty();
    let mut cmds = registry.commands();
    let a = cmds.spawn_empty();
    let b = cmds.spawn_empty();
    cmds.attach(b, root, None);
    cmds.attach(a, root, Some(b));
    cmds.detach(b);
    cmds.apply(&mut registry);
    assert_eq!(kids(&registry, root), [a]);
}

#[test]
fn entities_spawned_under_parents_are_linked_last_as_attach_links_them() {
    let mut registry = Registry::new();
    let [root, a, a1, a2, _, b] = tree(&mut registry);
    let leaf = registry.spawn_empty();
    let id = registry.register::<Score>();
    let links = registry.component_id::<Hierarchy>().unwrap();
    let mut cursor = registry.track_changes(links);
    let bytes = 7u32.to_ne_bytes();
    let spawned = registry
        .spawn_raw_under(&[(id, &bytes)], &[a, leaf, a])
        .unwrap();
    assert_eq!(kids(&registry, a), [a1, a2, spawned[0], spawned[2]]);
    assert_eq!(kids(&registry, leaf), [spawned[1]]);
    assert_eq!(kids(&registry, root), [a, b]);
    assert!(
        spawned
            .iter()
            .all(|&e| registry.get::<Score>(e).map(|s| s.v) == Some(7))
    );
    let changed = registry.read_changes(&mut cursor).unwrap();
    assert!(
        spawned
            .iter()
            .chain([&a, &leaf])
            .all(|e| changed.contains(e))
    );
    let dead = registry.spawn_empty();
    registry.despawn(dead);
    assert!(matches!(
        registry.spawn_raw_under(&[(id, &bytes)], &[dead]),
        Err(EcsError::DeadEntity(_))
    ));
}
