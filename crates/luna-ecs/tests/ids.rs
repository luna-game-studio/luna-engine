//! Entity ids fit JSON numbers exactly, and ids spawned from parallel command buffers do not
//! depend on the thread count.

use luna_ecs::{
    Access, ChannelDesc, Component, ComponentDesc, Entity, EventCursor, FieldDesc, QueryDesc,
    Registry, ScalarKind, component,
};

/// Entity counts shrink under Miri but still span several chunks per table.
fn n(full: u32) -> u32 {
    if cfg!(miri) { full / 50 } else { full }
}

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Link { pub row: u32, pub to: Option<Entity> } }
component! { pub struct Hit { pub target: Entity } }

const MAX_GENERATION: u32 = (1 << 21) - 1;

#[test]
#[cfg_attr(miri, ignore = "reuses one slot two million times")]
fn entity_bits_stay_below_2_pow_53() {
    let mut registry = Registry::new();
    let first = registry.spawn_empty();
    let mut e = first;
    let mut last = first;
    for _ in 0..=MAX_GENERATION {
        if e.index() != first.index() {
            break;
        }
        assert!(e.to_bits() < 1 << 53, "{e:?} has bits beyond 2^53");
        last = e;
        registry.despawn(e);
        e = registry.spawn_empty();
    }
    assert_eq!(last.generation(), MAX_GENERATION);
    assert_ne!(
        e.index(),
        first.index(),
        "a slot past its last generation is retired"
    );
    assert!(e.to_bits() < 1 << 53);
}

#[test]
fn bits_beyond_the_generation_cap_are_not_an_entity() {
    assert_eq!(Entity::from_bits(1 << 53), None);
    assert!(Entity::from_bits(((MAX_GENERATION as u64) << 32) | 7).is_some());
}

/// Each `Pos` row spawns two entities linking each other; returns every link, sorted.
fn linked_spawns(threads: usize) -> Vec<(Entity, u32, Entity)> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let mut registry = Registry::new();
        let rows: Vec<Entity> = (0..n(20_000))
            .map(|i| registry.spawn((Pos { x: i as f32 },)))
            .collect();
        // Freed slots make the allocator's free list part of the outcome.
        for &e in rows.iter().step_by(5) {
            registry.despawn(e);
        }
        registry
            .query::<(Entity, &Pos)>()
            .par_for_each_with_commands(&mut registry, |cmds, (e, p)| {
                let row = p.x as u32;
                let a = cmds.spawn_empty();
                let b = cmds.spawn((Link { row, to: Some(a) },));
                cmds.insert(a, (Link { row, to: Some(b) },));
                if row.is_multiple_of(7) {
                    cmds.despawn(e);
                }
            });
        let mut links = Vec::new();
        registry
            .query::<(Entity, &Link)>()
            .for_each(&mut registry, |(e, l)| {
                links.push((e, l.row, l.to.unwrap()))
            });
        for &(e, row, to) in &links {
            let back = registry
                .get::<Link>(to)
                .expect("a link points at a live entity");
            assert_eq!((back.row, back.to), (row, Some(e)));
        }
        links.sort();
        links
    })
}

#[test]
fn parallel_spawns_linking_each_other_get_the_same_ids_at_1_and_8_threads() {
    let one = linked_spawns(1);
    assert_eq!(one.len() as u32, 2 * (n(20_000) - n(20_000) / 5));
    assert_eq!(one, linked_spawns(8));
}

#[test]
fn an_event_naming_an_entity_spawned_in_the_same_parallel_buffer_names_the_real_one() {
    let mut registry = Registry::new();
    let ch = registry
        .register_channel(ChannelDesc {
            record: Hit::descriptor(),
            capacity: 1 << 16,
            payload_bytes: 0,
        })
        .unwrap();
    for i in 0..n(5_000) {
        registry.spawn((Pos { x: i as f32 },));
    }
    registry
        .query::<(&Pos,)>()
        .par_for_each_with_commands(&mut registry, |cmds, (p,)| {
            let e = cmds.spawn((Pos { x: -p.x },));
            cmds.send_event(ch, &e.to_bits().to_ne_bytes(), &[]);
        });
    let mut cursor = EventCursor {
        channel: ch,
        next: 0,
    };
    let targets: Vec<Entity> = registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|ev| Entity::from_bits(u64::from_ne_bytes(ev.record.try_into().unwrap())).unwrap())
        .collect();
    assert_eq!(targets.len() as u32, n(5_000));
    for (i, e) in targets.into_iter().enumerate() {
        assert_eq!(registry.get::<Pos>(e), Some(&Pos { x: -(i as f32) }));
    }
}

#[test]
fn raw_components_naming_entities_of_the_same_parallel_buffer_name_the_real_ones() {
    let mut registry = Registry::new();
    let pos = registry.register::<Pos>();
    let mut link = ComponentDesc::opaque("script::Link", 8, 8);
    link.fields.push(FieldDesc {
        name: "to".into(),
        offset: 0,
        kind: ScalarKind::Entity,
        count: 1,
        hint: Default::default(),
    });
    let link = registry.register_dynamic(link).unwrap();
    for i in 0..n(5_000) {
        registry.spawn((Pos { x: i as f32 },));
    }
    let mut q = registry
        .query_dynamic(QueryDesc {
            terms: vec![Access::Read(pos)],
            ..Default::default()
        })
        .unwrap();
    q.par_for_each_chunk_with_commands(&mut registry, |cmds, chunk| {
        for _ in 0..chunk.len {
            let a = cmds.spawn_empty();
            let b = cmds.spawn_empty();
            cmds.insert_raw(a, &[(link, &b.to_bits().to_ne_bytes())]);
            cmds.insert_raw(b, &[(link, &a.to_bits().to_ne_bytes())]);
        }
    });
    let to = |registry: &Registry, e: Entity| {
        let p = registry.get_raw(e, link)?;
        Entity::from_bits(unsafe { (p as *const u64).read() })
    };
    let mut linked = 0;
    let mut q = registry
        .query_dynamic(QueryDesc {
            terms: vec![Access::Entity, Access::Read(link)],
            ..Default::default()
        })
        .unwrap();
    let mut es = Vec::new();
    q.for_each_chunk_raw(&mut registry, |c| es.extend_from_slice(c.entities));
    for e in es {
        let other = to(&registry, e).expect("a link names a live entity");
        assert_eq!(to(&registry, other), Some(e));
        linked += 1;
    }
    assert_eq!(linked, 2 * n(5_000));
}

#[test]
fn entity_maps_keep_every_entity_apart() {
    let mut registry = Registry::new();
    let es: Vec<Entity> = (0..n(10_000)).map(|_| registry.spawn_empty()).collect();
    registry.despawn(es[0]);
    let reused = registry.spawn_empty();
    assert_eq!(reused.index(), es[0].index());
    let mut map = luna_ecs::EntityMap::default();
    for (i, &e) in es.iter().chain([&reused]).enumerate() {
        map.insert(e, i);
    }
    assert_eq!(map.len(), es.len() + 1);
    assert_eq!(map[&reused], es.len());
    assert!(es.iter().enumerate().all(|(i, e)| map[e] == i));
}
