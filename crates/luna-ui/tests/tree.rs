//! The UI tree on the Registry's hierarchy: edits, despawns, attaching and hot-plug.

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_ui::*;

fn app() -> (App, Entity) {
    let mut app = App::new();
    app.add_module(UiModule::default()).unwrap();
    let root = screen_root(&mut app.registry).unwrap();
    (app, root)
}

fn kids(registry: &Registry, e: Entity) -> Vec<Entity> {
    tree::children(registry, e)
}

/// Every node's children list it as their parent, down the whole subtree.
fn assert_consistent(registry: &Registry, parent: Entity) {
    for k in kids(registry, parent) {
        assert_eq!(tree::parent(registry, k), Some(parent));
        assert_consistent(registry, k);
    }
}

fn spawn_n(registry: &mut Registry, parent: Entity, n: usize) -> Vec<Entity> {
    (0..n)
        .map(|_| spawn(registry, "control", Some(parent)).unwrap())
        .collect()
}

#[test]
fn attach_inserts_before_a_sibling_or_last_and_moves_whole_subtrees() {
    let (mut app, root) = app();
    let w = &mut app.registry;
    let [a, b, c] = spawn_n(w, root, 3).try_into().unwrap();
    let d = spawn(w, "control", Some(a)).unwrap();
    assert_eq!(kids(w, root), [a, b, c]);
    w.move_before(c, a).unwrap();
    assert_eq!(kids(w, root), [c, a, b]);
    w.attach(a, b, None).unwrap();
    assert_eq!(kids(w, root), [c, b]);
    assert_eq!(kids(w, b), [a]);
    assert_eq!(kids(w, a), [d]);
    w.detach(b).unwrap();
    assert_eq!(kids(w, root), [c]);
    assert_eq!(tree::parent(w, b), None);
    assert_consistent(w, root);
    assert_consistent(w, b);
}

#[test]
fn spawn_before_a_sibling_and_add_spacer_at_the_start_keep_sibling_order() {
    let (mut app, root) = app();
    let w = &mut app.registry;
    let b = spawn(w, "hbox", Some(root)).unwrap();
    let [x, y] = spawn_n(w, b, 2).try_into().unwrap();
    let s = add_spacer(w, b, true).unwrap();
    assert_eq!(kids(w, b), [s, x, y]);
}

#[test]
fn a_raw_despawn_of_a_node_despawns_its_subtree_and_keeps_its_siblings_in_order() {
    let (mut app, root) = app();
    let w = &mut app.registry;
    let [a, b, c] = spawn_n(w, root, 3).try_into().unwrap();
    let kids_of_b = spawn_n(w, b, 3);
    let grandchild = spawn(w, "control", Some(kids_of_b[1])).unwrap();
    app.update();
    app.registry.despawn(b);
    assert!(kids_of_b.iter().all(|&k| !app.registry.contains(k)));
    assert!(!app.registry.contains(grandchild));
    assert_eq!(kids(&app.registry, root), [a, c]);
    app.update();
    assert_consistent(&app.registry, root);
}

#[test]
fn nodes_spawned_and_raw_despawned_in_one_frame_leave_a_laid_out_tree() {
    let (mut app, root) = app();
    let k = spawn_n(&mut app.registry, root, 4);
    app.registry.despawn(k[1]);
    app.update();
    assert_eq!(kids(&app.registry, root), [k[0], k[2], k[3]]);
    let o = PreOrder::build(&app.registry, root);
    assert_eq!(o.entities, [root, k[0], k[2], k[3]]);
}

#[test]
fn attaching_places_the_node_before_a_sibling_and_keeps_the_others_in_order() {
    let (mut app, root) = app();
    let w = &mut app.registry;
    let [a, b, c] = spawn_n(w, root, 3).try_into().unwrap();
    let [d, e, f] = spawn_n(w, a, 3).try_into().unwrap();
    w.attach(a, c, None).unwrap();
    assert_eq!(kids(w, root), [b, c]);
    assert_eq!(kids(w, c), [a]);
    assert_eq!(kids(w, a), [d, e, f]);
    w.attach(e, root, Some(b)).unwrap();
    assert_eq!(kids(w, root), [e, b, c]);
    assert_eq!(kids(w, a), [d, f]);
    w.attach(f, a, Some(d)).unwrap();
    assert_eq!(kids(w, a), [f, d]);
    w.detach(b).unwrap();
    assert_eq!(kids(w, root), [e, c]);
    app.update();
    assert_consistent(&app.registry, root);
}

#[test]
fn a_node_cannot_be_attached_under_itself_or_its_descendants() {
    let (mut app, root) = app();
    let w = &mut app.registry;
    let a = spawn(w, "control", Some(root)).unwrap();
    let b = spawn(w, "control", Some(a)).unwrap();
    assert!(w.attach(a, a, None).is_err());
    assert!(w.attach(a, b, None).is_err());
    assert!(w.attach(b, root, Some(b)).is_err());
    assert_eq!(kids(w, a), [b]);
}

#[test]
fn entities_without_ui_node_in_the_hierarchy_are_not_ui_children_or_parents() {
    let (mut app, root) = app();
    let w = &mut app.registry;
    let a = spawn(w, "control", Some(root)).unwrap();
    let other = w.spawn_empty();
    w.attach(other, a, None).unwrap();
    let b = spawn(w, "control", Some(a)).unwrap();
    assert_eq!(kids(w, a), [b]);
    let holder = w.spawn_empty();
    w.attach(root, holder, None).unwrap();
    assert_eq!(tree::parent(w, root), None);
    app.update();
    assert_eq!(app.registry.get::<UiRect>(b).unwrap().size, [0.0, 0.0]);
    assert!(app.registry.get::<UiRect>(other).is_none());
}

#[test]
fn preorder_lists_parents_before_children_with_subtree_ends_and_levels() {
    let (mut app, root) = app();
    let w = &mut app.registry;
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
    app.registry.get_mut::<UiRoot>(root).unwrap().size = [100.0, 50.0];
    let a = spawn(&mut app.registry, "control", Some(root)).unwrap();
    let b = spawn(&mut app.registry, "control", Some(a)).unwrap();
    app.registry.get_mut::<UiPlace>(a).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    app.update();
    app.disable_module(UI).unwrap();
    app.registry.get_mut::<UiRoot>(root).unwrap().size = [200.0, 80.0];
    app.update();
    assert_eq!(app.registry.get::<UiRect>(a).unwrap().size, [100.0, 50.0]);
    assert!(app.capabilities().of_module(UI).next().is_none());
    app.enable_module(UI).unwrap();
    app.update();
    assert_eq!(screen_root(&mut app.registry), Some(root));
    assert_eq!(kids(&app.registry, root), [a]);
    assert_eq!(kids(&app.registry, a), [b]);
    assert_eq!(app.registry.get::<UiRect>(a).unwrap().size, [200.0, 80.0]);
}

#[test]
fn layout_follows_nodes_moved_through_the_core_hierarchy() {
    let mut ui = testing::UiTestApp::new();
    let root = ui.root;
    let [a, b] = [ui.spawn("control", root), ui.spawn("control", root)];
    ui.place(a).offsets = [100.0, 50.0, 200.0, 150.0];
    ui.place(b).offsets = [10.0, 10.0, 20.0, 20.0];
    ui.step();
    assert_eq!(ui.get::<UiGlobal>(b).xform[4..], [10.0, 10.0]);
    ui.registry().attach(b, a, None).unwrap();
    ui.step();
    assert_eq!(ui.get::<UiGlobal>(b).xform[4..], [110.0, 60.0]);
    ui.registry().detach(b).unwrap();
    ui.registry().attach(b, root, Some(a)).unwrap();
    ui.step();
    assert_eq!(ui.get::<UiGlobal>(b).xform[4..], [10.0, 10.0]);
    assert_eq!(ui.registry().children(root).collect::<Vec<_>>(), [b, a]);
}
