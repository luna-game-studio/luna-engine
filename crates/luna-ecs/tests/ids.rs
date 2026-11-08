//! Entity ids fit JSON numbers exactly, and ids spawned from parallel command buffers do not
//! depend on the thread count.

use luna_ecs::{ChannelDesc, Component, Entity, EventCursor, World, component};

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
    let mut world = World::new();
    let first = world.spawn_empty();
    let mut e = first;
    let mut last = first;
    for _ in 0..=MAX_GENERATION {
        if e.index() != first.index() {
            break;
        }
        assert!(e.to_bits() < 1 << 53, "{e:?} has bits beyond 2^53");
        last = e;
        world.despawn(e);
        e = world.spawn_empty();
    }
    assert_eq!(last.generation(), MAX_GENERATION);
    assert_ne!(e.index(), first.index(), "a slot past its last generation is retired");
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
        let mut world = World::new();
        let rows: Vec<Entity> = (0..n(20_000))
            .map(|i| world.spawn((Pos { x: i as f32 },)))
            .collect();
        // Freed slots make the allocator's free list part of the outcome.
        for &e in rows.iter().step_by(5) {
            world.despawn(e);
        }
        world
            .query::<(Entity, &Pos)>()
            .par_for_each_with_commands(&mut world, |cmds, (e, p)| {
                let row = p.x as u32;
                let a = cmds.spawn_empty();
                let b = cmds.spawn((Link { row, to: Some(a) },));
                cmds.insert(a, (Link { row, to: Some(b) },));
                if row.is_multiple_of(7) {
                    cmds.despawn(e);
                }
            });
        let mut links = Vec::new();
        world
            .query::<(Entity, &Link)>()
            .for_each(&mut world, |(e, l)| links.push((e, l.row, l.to.unwrap())));
        for &(e, row, to) in &links {
            let back = world.get::<Link>(to).expect("a link points at a live entity");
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
    let mut world = World::new();
    let ch = world
        .register_channel(ChannelDesc {
            record: Hit::descriptor(),
            capacity: 1 << 16,
            payload_bytes: 0,
        })
        .unwrap();
    for i in 0..n(5_000) {
        world.spawn((Pos { x: i as f32 },));
    }
    world
        .query::<(&Pos,)>()
        .par_for_each_with_commands(&mut world, |cmds, (p,)| {
            let e = cmds.spawn((Pos { x: -p.x },));
            cmds.send_event(ch, &e.to_bits().to_ne_bytes(), &[]);
        });
    let mut cursor = EventCursor {
        channel: ch,
        next: 0,
    };
    let targets: Vec<Entity> = world
        .read_events(&mut cursor)
        .unwrap()
        .map(|ev| Entity::from_bits(u64::from_ne_bytes(ev.record.try_into().unwrap())).unwrap())
        .collect();
    assert_eq!(targets.len() as u32, n(5_000));
    for (i, e) in targets.into_iter().enumerate() {
        assert_eq!(world.get::<Pos>(e), Some(&Pos { x: -(i as f32) }));
    }
}
