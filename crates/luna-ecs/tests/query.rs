use std::collections::HashSet;
use std::sync::Mutex;

use luna_ecs::{Access, ComponentDesc, Entity, QueryDesc, World, component};

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }
component! { pub struct Frozen {} }
component! { pub struct Spawned { pub from: u32 } }

#[test]
fn for_each_visits_every_matching_entity_across_tables() {
    let mut world = World::new();
    world.spawn((Pos { x: 0.0 }, Vel { x: 1.0 }));
    world.spawn((Pos { x: 0.0 }, Vel { x: 2.0 }, Frozen {}));
    world.spawn((Pos { x: 0.0 },));
    let mut q = world.query::<(&mut Pos, &Vel)>();
    q.for_each(&mut world, |(p, v)| p.x += v.x);
    let mut xs = Vec::new();
    world.query::<(&Pos,)>().for_each(&mut world, |(p,)| xs.push(p.x));
    xs.sort_by(f32::total_cmp);
    assert_eq!(xs, vec![0.0, 1.0, 2.0]);
}

#[test]
fn with_and_without_filter_tables() {
    let mut world = World::new();
    let a = world.spawn((Pos { x: 1.0 }, Frozen {}));
    let b = world.spawn((Pos { x: 2.0 },));
    let mut frozen = Vec::new();
    world.query::<(Entity, &Pos)>().with::<Frozen>().for_each(&mut world, |(e, _)| frozen.push(e));
    let mut thawed = Vec::new();
    world.query::<(Entity, &Pos)>().without::<Frozen>().for_each(&mut world, |(e, _)| thawed.push(e));
    assert_eq!((frozen, thawed), (vec![a], vec![b]));
}

#[test]
fn query_sees_tables_created_after_it() {
    let mut world = World::new();
    let mut q = world.query::<(&Pos,)>();
    assert_eq!(q.count(&mut world), 0);
    world.spawn((Pos { x: 1.0 }, Vel { x: 0.0 }));
    world.spawn((Pos { x: 1.0 },));
    assert_eq!(q.count(&mut world), 2);
}

#[test]
fn changed_filter_reports_only_rows_written_since_the_last_run() {
    let mut world = World::new();
    let a = world.spawn((Pos { x: 1.0 },));
    let b = world.spawn((Pos { x: 2.0 },));
    let mut changed = world.query::<(Entity,)>().changed::<Pos>();
    let collect = |q: &mut luna_ecs::QueryState<(Entity,)>, w: &mut World| {
        let mut v = Vec::new();
        q.for_each(w, |(e,)| v.push(e));
        v.sort();
        v
    };
    assert_eq!(collect(&mut changed, &mut world), vec![a, b]);
    assert_eq!(collect(&mut changed, &mut world), vec![]);
    world.get_mut::<Pos>(b).unwrap().x = 3.0;
    assert_eq!(collect(&mut changed, &mut world), vec![b]);
    world.query::<(&mut Pos,)>().for_each(&mut world, |_| {});
    assert_eq!(collect(&mut changed, &mut world), vec![a, b]);
}

#[test]
fn a_query_writing_and_filtering_the_same_component_does_not_retrigger_itself() {
    let mut world = World::new();
    world.spawn((Pos { x: 1.0 },));
    let mut q = world.query::<(&mut Pos,)>().changed::<Pos>();
    assert_eq!(q.count(&mut world), 1);
    let mut n = 0;
    q.for_each(&mut world, |_| n += 1);
    assert_eq!(n, 0, "rows stamped by the count run are older than the count's own last run");
}

#[test]
fn par_for_each_processes_all_rows_using_several_threads() {
    let mut world = World::new();
    for i in 0..100_000 {
        if i % 2 == 0 {
            world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 }));
        } else {
            world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 }, Frozen {}));
        }
    }
    let threads = Mutex::new(HashSet::new());
    world.query::<(&mut Pos, &Vel)>().par_for_each(&mut world, |(p, v)| {
        p.x += v.x;
        threads.lock().unwrap().insert(std::thread::current().id());
    });
    let mut sum = 0.0f64;
    world.query::<(&Pos,)>().for_each(&mut world, |(p,)| sum += p.x as f64);
    assert_eq!(sum, (0..100_000).map(|i| i as f64 + 1.0).sum::<f64>());
    if rayon::current_num_threads() > 1 {
        assert!(threads.lock().unwrap().len() > 1);
    }
}

#[test]
fn commands_from_parallel_chunks_apply_in_row_order() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut world = World::new();
            for i in 0..20_000u32 {
                world.spawn((Pos { x: i as f32 },));
            }
            world.query::<(Entity, &Pos)>().par_for_each_with_commands(&mut world, |cmds, (e, p)| {
                if (p.x as u32).is_multiple_of(1000) {
                    cmds.spawn((Spawned { from: p.x as u32 },));
                    cmds.despawn(e);
                }
            });
            let mut order = Vec::new();
            world.query::<(Entity, &Spawned)>().for_each(&mut world, |(e, s)| order.push((e.index(), s.from)));
            order.sort();
            (world.entity_count(), order.into_iter().map(|(_, f)| f).collect::<Vec<_>>())
        })
    };
    let (count, serial) = run(1);
    assert_eq!(count, 20_000);
    // Row order: spawn(from 0) takes a fresh index 20000, then each later spawn reuses the
    // index despawned just before it.
    assert_eq!(serial, (1..20).map(|i| i * 1000).chain([0]).collect::<Vec<_>>());
    assert_eq!(run(8), (count, serial));
}

#[test]
fn dynamic_query_hands_out_raw_chunks() {
    let mut world = World::new();
    let score = world.register_dynamic(ComponentDesc::opaque("script::Score", 4, 4)).unwrap();
    for i in 0..1000u32 {
        world.spawn_raw(&[(score, &i.to_ne_bytes())]).unwrap();
    }
    let mut q = world.query_dynamic(QueryDesc { terms: vec![Access::Write(score)], ..Default::default() }).unwrap();
    q.par_for_each_chunk_raw(&mut world, |chunk| {
        let col = chunk.columns[0] as *mut u32;
        for r in 0..chunk.len {
            unsafe { *col.add(r) *= 2 };
        }
    });
    let mut total = 0u64;
    q.for_each_chunk_raw(&mut world, |chunk| {
        assert_eq!(chunk.entities.len(), chunk.len);
        let col = chunk.columns[0] as *const u32;
        total += (0..chunk.len).map(|r| unsafe { *col.add(r) } as u64).sum::<u64>();
    });
    assert_eq!(total, 2 * (0..1000u64).sum::<u64>());
}

#[test]
fn conflicting_access_is_rejected() {
    let mut world = World::new();
    let id = world.register_dynamic(ComponentDesc::opaque("x", 4, 4)).unwrap();
    assert!(world.query_dynamic(QueryDesc { terms: vec![Access::Read(id), Access::Write(id)], ..Default::default() }).is_err());
    assert!(world.query_dynamic(QueryDesc { terms: vec![Access::Write(id), Access::Write(id)], ..Default::default() }).is_err());
}
