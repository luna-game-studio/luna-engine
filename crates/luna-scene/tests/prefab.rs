use luna_ecs::{Entity, Prefab, World, component};
use luna_scene::{Codecs, PrefabInstance, Transform};
use serde_json::json;

component! {
    /// Joins two bodies, as a physics joint does.
    pub struct Joint { pub a: Option<Entity>, pub b: Option<Entity> }
}

component! { pub struct Body { pub mass: f32 } }

/// A door prefab: a frame and a hinged panel, joined by a joint entity under the frame.
fn door(w: &mut World) -> (Entity, Entity, Entity) {
    let frame = w.spawn((Prefab {}, Body { mass: 0.0 }, Transform::IDENTITY));
    let panel = w.spawn((
        Prefab {},
        Body { mass: 5.0 },
        Transform::from_translation([1.0, 0.0, 0.0]),
    ));
    let hinge = w.spawn((
        Prefab {},
        Joint {
            a: Some(frame),
            b: Some(panel),
        },
    ));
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
        Joint {
            a: Some(root),
            b: Some(new_panel)
        }
    );
    assert_eq!(w.get::<Body>(new_panel).unwrap().mass, 5.0);
    for e in [root, new_panel, new_hinge] {
        assert!(w.get::<Prefab>(e).is_none(), "the copy is not a prefab");
    }
    assert_eq!(bodies(&mut w), 2, "the copy is simulated");
    assert_eq!(
        *w.get::<Joint>(hinge).unwrap(),
        Joint {
            a: Some(frame),
            b: Some(panel)
        }
    );
}

#[test]
fn instantiate_keeps_references_outside_the_prefab() {
    let mut w = World::new();
    let (frame, panel, hinge) = door(&mut w);
    let wall = w.spawn((Body { mass: 0.0 },));
    w.get_mut::<Joint>(hinge).unwrap().a = Some(wall);

    let root = luna_scene::instantiate(&mut w, frame, None).unwrap();
    let new_hinge = w.children(root).nth(1).unwrap();
    let new_panel = w.children(root).next().unwrap();
    assert_ne!(new_panel, panel);
    assert_eq!(
        *w.get::<Joint>(new_hinge).unwrap(),
        Joint {
            a: Some(wall),
            b: Some(new_panel)
        }
    );
}

fn door_json() -> serde_json::Value {
    json!({ "entities": [
        { "id": 1, "components": {
            "luna-ecs::Prefab": {},
            "luna-scene::Body": { "mass": 0.0 },
            "luna-scene::Transform": { "translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] }
        } },
        { "id": 2, "parent": 1, "components": {
            "luna-scene::Body": { "mass": 5.0 }
        }, "blobs": { "prefab::sound": [1, 2, 3] } },
        { "id": 3, "parent": 1, "components": {
            "luna-scene::Joint": { "a": 1, "b": 2 }
        } }
    ] })
}

fn registered() -> World {
    let mut w = World::new();
    w.register::<Body>();
    w.register::<Joint>();
    w.register::<Transform>();
    w
}

#[test]
fn a_scene_round_trips_from_json_through_binary_back_to_json() {
    let w = registered();
    let codecs = Codecs::new();
    let binary = luna_scene::from_json(&w, &door_json(), &codecs).unwrap();
    assert_eq!(luna_scene::to_json(&binary, &codecs).unwrap(), door_json());
}

#[test]
fn a_loaded_prefab_scene_tags_every_entity_and_copies_with_remapped_references() {
    let mut w = registered();
    let binary = luna_scene::from_json(&w, &door_json(), &Codecs::new()).unwrap();
    let prefab = luna_scene::load(&mut w, &binary, None).unwrap();
    let parts: Vec<Entity> = w.children(prefab).collect();
    for e in [prefab, parts[0], parts[1]] {
        assert!(w.get::<Prefab>(e).is_some());
    }
    let sound = w.blob_id("prefab::sound").unwrap();
    assert_eq!(w.blob(parts[0], sound), Some(&[1u8, 2, 3][..]));

    let copy = luna_scene::instantiate(&mut w, prefab, None).unwrap();
    let kids: Vec<Entity> = w.children(copy).collect();
    assert_eq!(
        *w.get::<Joint>(kids[1]).unwrap(),
        Joint {
            a: Some(copy),
            b: Some(kids[0])
        }
    );
    assert_eq!(w.blob(kids[0], sound), Some(&[1u8, 2, 3][..]));
}

#[test]
fn a_json_scene_naming_an_unknown_component_or_entity_is_refused() {
    let w = registered();
    let unknown = json!({ "entities": [{ "id": 1, "components": { "game::Nope": {} } }] });
    let err = luna_scene::from_json(&w, &unknown, &Codecs::new()).unwrap_err();
    assert!(err.contains("game::Nope"), "{err}");
    let dangling =
        json!({ "entities": [{ "id": 1, "components": { "luna-scene::Joint": { "a": 7 } } }] });
    let err = luna_scene::from_json(&w, &dangling, &Codecs::new()).unwrap_err();
    assert!(err.contains('7'), "{err}");
}
