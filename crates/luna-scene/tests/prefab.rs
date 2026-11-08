use luna_ecs::{Entity, Prefab, World, component};
use luna_scene::{PrefabInstance, Transform};

component! {
    /// Joins two bodies, as a physics joint does.
    pub struct Joint { pub a: Option<Entity>, pub b: Option<Entity> }
}

component! { pub struct Body { pub mass: f32 } }

/// A door prefab: a frame and a hinged panel, joined by a joint entity under the frame.
fn door(w: &mut World) -> (Entity, Entity, Entity) {
    let frame = w.spawn((Prefab {}, Body { mass: 0.0 }, Transform::IDENTITY));
    let panel = w.spawn((Prefab {}, Body { mass: 5.0 }, Transform::from_translation([1.0, 0.0, 0.0])));
    let hinge = w.spawn((Prefab {}, Joint { a: Some(frame), b: Some(panel) }));
    w.attach(panel, frame, None).unwrap();
    w.attach(hinge, frame, None).unwrap();
    (frame, panel, hinge)
}

fn bodies(w: &mut World) -> usize {
    let mut n = 0;
    w.query::<&Body>().for_each(w, |_| n += 1);
    n
}

#[test]
fn a_prefab_with_an_internal_joint_instantiates_with_remapped_references() {
    let mut w = World::new();
    let (frame, panel, hinge) = door(&mut w);
    let level = w.spawn_empty();
    assert_eq!(bodies(&mut w), 0, "prefab entities are not simulated");

    let root = luna_scene::instantiate(&mut w, frame, Some(level)).unwrap();
    assert_eq!(w.parent(root), Some(level));
    assert_eq!(w.get::<PrefabInstance>(root).unwrap().prefab, Some(frame));
    let kids: Vec<Entity> = w.children(root).collect();
    let (new_panel, new_hinge) = (kids[0], kids[1]);
    assert!(![frame, panel, hinge].contains(&new_panel) && new_hinge != hinge);
    assert_eq!(
        *w.get::<Joint>(new_hinge).unwrap(),
        Joint { a: Some(root), b: Some(new_panel) }
    );
    assert_eq!(w.get::<Body>(new_panel).unwrap().mass, 5.0);
    for e in [root, new_panel, new_hinge] {
        assert!(w.get::<Prefab>(e).is_none(), "the copy is not a prefab");
    }
    assert_eq!(bodies(&mut w), 2, "the copy is simulated");
    assert_eq!(*w.get::<Joint>(hinge).unwrap(), Joint { a: Some(frame), b: Some(panel) });
}
