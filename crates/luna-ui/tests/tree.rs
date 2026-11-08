//! Tree edits, the repair after raw despawns, request components and hot-plug.

use luna_app::App;
use luna_ecs::{Entity, World};
use luna_ui::*;

fn app() -> (App, Entity) {
    let mut app = App::new();
    app.add_module(UiModule).unwrap();
    let root = screen_root(&mut app.world).unwrap();
    (app, root)
}

fn kids(world: &World, e: Entity) -> Vec<Entity> {
    tree::children(world, e)
}

/// Every link agrees with its counterpart: parent ↔ first / last child, next ↔ prev.
fn assert_consistent(world: &World, parent: Entity) {
    let kids = kids(world, parent);
    let n = world.get::<UiNode>(parent).unwrap();
    assert_eq!(n.first_child, kids.first().copied());
    assert_eq!(n.last_child, kids.last().copied());
    for (i, &k) in kids.iter().enumerate() {
        let n = world.get::<UiNode>(k).unwrap();
        assert_eq!(n.parent, Some(parent));
        assert_eq!(n.prev_sibling, i.checked_sub(1).map(|j| kids[j]));
        assert_eq!(n.next_sibling, kids.get(i + 1).copied());
        assert_consistent(world, k);
    }
}

fn spawn_n(world: &mut World, parent: Entity, n: usize) -> Vec<Entity> {
    (0..n)
        .map(|_| spawn(world, "control", Some(parent)).unwrap())
        .collect()
}

#[test]
fn attach_inserts_before_a_sibling_or_last_and_moves_whole_subtrees() {
    let (mut app, root) = app();
    let w = &mut app.world;
    let [a, b, c] = spawn_n(w, root, 3).try_into().unwrap();
    let d = spawn(w, "control", Some(a)).unwrap();
    assert_eq!(kids(w, root), [a, b, c]);
    tree::move_before(w, c, a).unwrap();
    assert_eq!(kids(w, root), [c, a, b]);
    tree::attach(w, a, b, None).unwrap();
    assert_eq!(kids(w, root), [c, b]);
    assert_eq!(kids(w, b), [a]);
    assert_eq!(kids(w, a), [d]);
    tree::detach(w, b);
    assert_eq!(kids(w, root), [c]);
    assert_eq!(tree::parent(w, b), None);
    assert_consistent(w, root);
    assert_consistent(w, b);
}

#[test]
fn a_node_cannot_be_attached_under_itself_or_its_descendants() {
    let (mut app, root) = app();
    let w = &mut app.world;
    let a = spawn(w, "control", Some(root)).unwrap();
    let b = spawn(w, "control", Some(a)).unwrap();
    assert!(tree::attach(w, a, a, None).is_err());
    assert!(tree::attach(w, a, b, None).is_err());
    assert!(tree::attach(w, b, root, Some(b)).is_err());
    assert_eq!(kids(w, a), [b]);
}

#[test]
fn despawn_recursive_removes_the_subtree_and_relinks_siblings() {
    let (mut app, root) = app();
    let w = &mut app.world;
    let [a, b, c] = spawn_n(w, root, 3).try_into().unwrap();
    let d = spawn(w, "control", Some(b)).unwrap();
    tree::despawn_recursive(w, b);
    assert!(!w.contains(b) && !w.contains(d));
    assert_eq!(kids(w, root), [a, c]);
    assert_consistent(w, root);
}

#[test]
fn a_raw_despawned_parent_takes_its_children_along() {
    let (mut app, root) = app();
    let w = &mut app.world;
    let [a, b] = spawn_n(w, root, 2).try_into().unwrap();
    let kids_of_a = spawn_n(w, a, 3);
    let grandchild = spawn(w, "control", Some(kids_of_a[1])).unwrap();
    app.update();
    app.world.despawn(a);
    app.update();
    assert!(kids_of_a.iter().all(|&k| !app.world.contains(k)));
    assert!(!app.world.contains(grandchild));
    assert_eq!(kids(&app.world, root), [b]);
    assert_consistent(&app.world, root);
}

#[test]
fn raw_despawned_siblings_are_bridged_in_order() {
    let (mut app, root) = app();
    let k = spawn_n(&mut app.world, root, 7);
    app.update();
    for i in [0, 2, 3, 6] {
        app.world.despawn(k[i]);
    }
    app.update();
    assert_eq!(kids(&app.world, root), [k[1], k[4], k[5]]);
    assert_consistent(&app.world, root);
}

#[test]
fn siblings_spawned_and_raw_despawned_in_one_frame_still_leave_a_consistent_tree() {
    let (mut app, root) = app();
    let k = spawn_n(&mut app.world, root, 4);
    app.world.despawn(k[1]);
    app.update();
    assert_eq!(kids(&app.world, root), [k[0], k[2], k[3]]);
    assert_consistent(&app.world, root);
}

#[test]
fn requests_inserted_in_one_run_spawn_before_they_attach() {
    let (mut app, root) = app();
    let w = &mut app.world;
    let kind = names(w).intern("control");
    let b = spawn_n(w, root, 1)[0];
    w.begin_run();
    let c = w.spawn((UiSpawnKind {
        parent: Some(root),
        before: None,
        kind,
    },));
    w.insert(
        b,
        (UiAttach {
            parent: Some(c),
            before: None,
        },),
    );
    w.end_run();
    app.update();
    assert_eq!(kids(&app.world, root), [c]);
    assert_eq!(kids(&app.world, c), [b]);
}

#[test]
fn requests_apply_in_the_order_they_were_inserted() {
    let (mut app, root) = app();
    let w = &mut app.world;
    let [a, b] = spawn_n(w, root, 2).try_into().unwrap();
    let kind = names(w).intern("control");
    let c = w.spawn((UiSpawnKind {
        parent: Some(root),
        before: Some(a),
        kind,
    },));
    w.insert(
        b,
        (UiAttach {
            parent: Some(c),
            before: None,
        },),
    );
    w.insert(a, (UiDetach {},));
    w.insert(
        a,
        (UiAttach {
            parent: Some(root),
            before: None,
        },),
    );
    app.update();
    let w = &app.world;
    assert_eq!(kids(w, root), [c, a]);
    assert_eq!(kids(w, c), [b]);
    assert!(w.get::<UiAttach>(a).is_none() && w.get::<UiSpawnKind>(c).is_none());
    assert_eq!(w.get::<UiKind>(c).unwrap().kind, kind);

    app.world.insert(c, (UiDespawn {},));
    app.update();
    assert!(!app.world.contains(c) && !app.world.contains(b));
    assert_eq!(kids(&app.world, root), [a]);
}

#[test]
fn preorder_lists_parents_before_children_with_subtree_ends_and_levels() {
    let (mut app, root) = app();
    let w = &mut app.world;
    let [a, b] = spawn_n(w, root, 2).try_into().unwrap();
    let [c, d] = spawn_n(w, a, 2).try_into().unwrap();
    let o = PreOrder::build(w, root);
    assert_eq!(o.entities, [root, a, c, d, b]);
    assert_eq!(o.depth, [0, 1, 2, 2, 1]);
    assert_eq!(o.parent, [u32::MAX, 0, 1, 1, 0]);
    assert_eq!(o.end, [5, 4, 3, 4, 5]);
    assert_eq!(o.by_level, [0, 1, 4, 2, 3]);
    assert_eq!(o.level_start, [0, 1, 3, 5]);
}

#[test]
fn disabling_and_enabling_the_module_keeps_the_tree_and_lays_it_out_again() {
    let (mut app, root) = app();
    app.world.get_mut::<UiRoot>(root).unwrap().size = [100.0, 50.0];
    let a = spawn(&mut app.world, "control", Some(root)).unwrap();
    let b = spawn(&mut app.world, "control", Some(a)).unwrap();
    app.world.get_mut::<UiPlace>(a).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    app.update();
    app.disable_module(UI).unwrap();
    app.world.get_mut::<UiRoot>(root).unwrap().size = [200.0, 80.0];
    app.update();
    assert_eq!(app.world.get::<UiRect>(a).unwrap().size, [100.0, 50.0]);
    assert!(app.capabilities().of_module(UI).next().is_none());
    app.enable_module(UI).unwrap();
    app.update();
    assert_eq!(screen_root(&mut app.world), Some(root));
    assert_eq!(kids(&app.world, root), [a]);
    assert_eq!(kids(&app.world, a), [b]);
    assert_eq!(app.world.get::<UiRect>(a).unwrap().size, [200.0, 80.0]);
}
