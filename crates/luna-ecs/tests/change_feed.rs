use luna_ecs::{ChangeFeed, ChangeKind, ChangeLogKey, Entity, Poll, Registry, component};

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }

fn sorted(mut v: Vec<Entity>) -> Vec<Entity> {
    v.sort();
    v
}

fn component(key: ChangeLogKey) -> impl FnOnce(&mut Registry) -> Vec<ChangeLogKey> {
    move |_| vec![key]
}

fn components(keys: [ChangeLogKey; 2]) -> impl FnOnce(&mut Registry) -> Vec<ChangeLogKey> {
    move |_| keys.to_vec()
}

#[test]
fn the_first_poll_asks_for_a_rescan_and_the_next_ones_say_what_changed_once() {
    let mut registry = Registry::new();
    let pos = ChangeLogKey::Component(registry.register::<Pos>());
    let early = registry.spawn((Pos { x: 0.0 },));
    let late = registry.spawn((Pos { x: 0.0 },));
    let mut feed = ChangeFeed::default();

    assert_eq!(
        feed.poll(&mut registry, component(pos)),
        Poll::Missed,
        "not following the log yet"
    );
    assert_eq!(
        feed.poll(&mut registry, component(pos)),
        Poll::Nothing,
        "nothing happened"
    );
    assert_eq!(
        feed.poll(&mut registry, component(pos)),
        Poll::Nothing,
        "still nothing"
    );

    registry.get_mut::<Pos>(early).unwrap().x = 1.0;
    registry.get_mut::<Pos>(late).unwrap().x = 2.0;
    registry.get_mut::<Pos>(early).unwrap().x = 3.0;
    assert_eq!(
        feed.poll(&mut registry, component(pos)),
        Poll::Changed(sorted(vec![early, late])),
        "each entity once"
    );
    assert_eq!(
        feed.poll(&mut registry, component(pos)),
        Poll::Nothing,
        "read once"
    );
}

#[test]
fn a_feed_over_two_logs_reports_an_entity_that_changed_in_both_once() {
    let mut registry = Registry::new();
    let pos = ChangeLogKey::Component(registry.register::<Pos>());
    let vel = ChangeLogKey::Component(registry.register::<Vel>());
    let e = registry.spawn((Pos { x: 0.0 }, Vel { x: 0.0 }));
    let mut feed = ChangeFeed::default();
    assert_eq!(
        feed.poll(&mut registry, components([pos, vel])),
        Poll::Missed
    );

    registry.get_mut::<Pos>(e).unwrap().x = 1.0;
    registry.get_mut::<Vel>(e).unwrap().x = 1.0;
    assert_eq!(
        feed.poll(&mut registry, components([pos, vel])),
        Poll::Changed(vec![e])
    );
}

#[test]
fn a_feed_over_a_blob_log_sees_the_entities_that_set_it() {
    let mut registry = Registry::new();
    let mesh = ChangeLogKey::Blob(registry.register_blob("test::mesh"));
    let e = registry.spawn((Pos { x: 0.0 },));
    let mut feed = ChangeFeed::default();
    assert_eq!(feed.poll(&mut registry, component(mesh)), Poll::Missed);

    registry.set_blob(e, mesh_id(mesh), vec![1u8, 2, 3]);
    assert_eq!(
        feed.poll(&mut registry, component(mesh)),
        Poll::Changed(vec![e])
    );
    assert_eq!(feed.poll(&mut registry, component(mesh)), Poll::Nothing);
}

fn mesh_id(key: ChangeLogKey) -> luna_ecs::BlobId {
    match key {
        ChangeLogKey::Blob(id) => id,
        ChangeLogKey::Component(_) => unreachable!("a blob log"),
    }
}

#[test]
fn a_feed_that_falls_behind_a_trimmed_log_asks_for_a_rescan_and_carries_on() {
    let mut registry = Registry::new();
    let pos = ChangeLogKey::Component(registry.register::<Pos>());
    let e = registry.spawn((Pos { x: 0.0 },));
    let mut feed = ChangeFeed::default();
    assert_eq!(feed.poll(&mut registry, component(pos)), Poll::Missed);

    for _ in 0..10_000 {
        registry.get_mut::<Pos>(e).unwrap().x += 1.0;
    }
    assert_eq!(
        feed.poll(&mut registry, component(pos)),
        Poll::Missed,
        "the log dropped entries the feed had not read"
    );

    registry.get_mut::<Pos>(e).unwrap().x += 1.0;
    assert_eq!(
        feed.poll(&mut registry, component(pos)),
        Poll::Changed(vec![e]),
        "carries on from the new end"
    );
}

#[test]
fn poll_kinds_reports_every_change_in_log_order() {
    let mut registry = Registry::new();
    let pos = ChangeLogKey::Component(registry.register::<Pos>());
    let e = registry.spawn((Pos { x: 0.0 },));
    let mut feed = ChangeFeed::default();
    assert!(matches!(
        feed.poll_kinds(&mut registry, component(pos)),
        Poll::Missed
    ));

    registry.get_mut::<Pos>(e).unwrap().x = 1.0;
    registry.remove::<Pos>(e);
    assert_eq!(
        feed.poll_kinds(&mut registry, component(pos)),
        Poll::Changed(vec![(e, ChangeKind::Written), (e, ChangeKind::Removed)])
    );
    assert_eq!(
        feed.poll_kinds(&mut registry, component(pos)),
        Poll::Nothing
    );
}
