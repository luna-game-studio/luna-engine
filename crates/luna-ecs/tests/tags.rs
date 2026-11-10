use luna_ecs::{Disabled, Entity, Prefab, Registry, component};

component! { pub struct Pos { pub x: f32 } }

fn matched(
    registry: &mut Registry,
    mut q: luna_ecs::QueryState<(Entity, &'static Pos)>,
) -> Vec<Entity> {
    let mut out = Vec::new();
    q.for_each(registry, |(e, _)| out.push(e));
    out
}

#[test]
fn queries_skip_prefab_and_disabled_entities_unless_they_name_the_tag() {
    let mut w = Registry::new();
    let plain = w.spawn((Pos { x: 1.0 },));
    let prefab = w.spawn((Pos { x: 2.0 }, Prefab {}));
    let off = w.spawn((Pos { x: 3.0 }, Disabled {}));

    let q = w.query::<(Entity, &Pos)>();
    assert_eq!(matched(&mut w, q), vec![plain]);
    let q = w.query::<(Entity, &Pos)>().with::<Prefab>();
    assert_eq!(matched(&mut w, q), vec![prefab]);
    let q = w.query::<(Entity, &Pos)>().with::<Disabled>();
    assert_eq!(matched(&mut w, q), vec![off]);
}

#[test]
fn a_kept_query_drops_an_entity_once_it_is_disabled() {
    let mut w = Registry::new();
    let e = w.spawn((Pos { x: 1.0 },));
    let mut q = w.query::<(Entity, &Pos)>();
    let mut seen = Vec::new();
    q.for_each(&mut w, |(e, _)| seen.push(e));
    assert_eq!(seen, vec![e]);

    w.insert(e, (Disabled {},));
    seen.clear();
    q.for_each(&mut w, |(e, _)| seen.push(e));
    assert!(seen.is_empty());

    w.remove::<Disabled>(e);
    q.for_each(&mut w, |(e, _)| seen.push(e));
    assert_eq!(seen, vec![e]);
}
