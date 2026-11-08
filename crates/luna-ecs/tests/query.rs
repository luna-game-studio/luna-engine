use std::collections::HashSet;
use std::sync::Mutex;

use luna_ecs::{Access, ComponentDesc, Entity, ParallelMode, QueryDesc, World, component};

/// Entity counts shrink under Miri but still span several chunks per table.
fn n(full: u32) -> u32 {
    if cfg!(miri) { full / 50 } else { full }
}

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
    q.for_each(&mut world, |(mut p, v)| p.x += v.x);
    let mut xs = Vec::new();
    world
        .query::<(&Pos,)>()
        .for_each(&mut world, |(p,)| xs.push(p.x));
    xs.sort_by(f32::total_cmp);
    assert_eq!(xs, vec![0.0, 1.0, 2.0]);
}

#[test]
fn with_and_without_filter_tables() {
    let mut world = World::new();
    let a = world.spawn((Pos { x: 1.0 }, Frozen {}));
    let b = world.spawn((Pos { x: 2.0 },));
    let mut frozen = Vec::new();
    world
        .query::<(Entity, &Pos)>()
        .with::<Frozen>()
        .for_each(&mut world, |(e, _)| frozen.push(e));
    let mut thawed = Vec::new();
    world
        .query::<(Entity, &Pos)>()
        .without::<Frozen>()
        .for_each(&mut world, |(e, _)| thawed.push(e));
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
    world
        .query::<(&mut Pos,)>()
        .for_each(&mut world, |(mut p,)| p.x += 1.0);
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
    assert_eq!(
        n, 0,
        "rows stamped by the count run are older than the count's own last run"
    );
}

#[test]
fn par_for_each_processes_all_rows_using_several_threads() {
    let mut world = World::new();
    let count = n(100_000);
    for i in 0..count {
        if i % 2 == 0 {
            world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 }));
        } else {
            world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 }, Frozen {}));
        }
    }
    let threads = Mutex::new(HashSet::new());
    world
        .query::<(&mut Pos, &Vel)>()
        .par_for_each(&mut world, |(mut p, v)| {
            p.x += v.x;
            threads.lock().unwrap().insert(std::thread::current().id());
        });
    let mut sum = 0.0f64;
    world
        .query::<(&Pos,)>()
        .for_each(&mut world, |(p,)| sum += p.x as f64);
    assert_eq!(sum, (0..count).map(|i| i as f64 + 1.0).sum::<f64>());
    if rayon::current_num_threads() > 1 {
        assert!(threads.lock().unwrap().len() > 1);
    }
}

#[test]
fn commands_from_parallel_chunks_apply_in_row_order_whatever_the_thread_count() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let mut world = World::new();
            for i in 0..n(20_000) {
                world.spawn((Pos { x: i as f32 },));
            }
            let step = n(20_000) / 20;
            world.query::<(Entity, &Pos)>().par_for_each_with_commands(
                &mut world,
                |cmds, (e, p)| {
                    if (p.x as u32).is_multiple_of(step) {
                        cmds.spawn((Spawned { from: p.x as u32 },));
                        cmds.despawn(e);
                    }
                },
            );
            // Rows of the Spawned table are in command application order.
            let mut order = Vec::new();
            world
                .query::<(&Spawned,)>()
                .for_each(&mut world, |(s,)| order.push(s.from));
            (world.entity_count(), order)
        })
    };
    let expected = (
        n(20_000) as usize,
        (0..20).map(|i| i * (n(20_000) / 20)).collect::<Vec<_>>(),
    );
    assert_eq!(run(1), expected);
    assert_eq!(run(8), expected);
}

#[test]
fn dynamic_query_hands_out_raw_chunks() {
    let mut world = World::new();
    let score = world
        .register_dynamic(ComponentDesc::opaque("script::Score", 4, 4))
        .unwrap();
    for i in 0..1000u32 {
        world.spawn_raw(&[(score, &i.to_ne_bytes())]).unwrap();
    }
    let mut q = world
        .query_dynamic(QueryDesc {
            terms: vec![Access::Write(score)],
            ..Default::default()
        })
        .unwrap();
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
        total += (0..chunk.len)
            .map(|r| unsafe { *col.add(r) } as u64)
            .sum::<u64>();
    });
    assert_eq!(total, 2 * (0..1000u64).sum::<u64>());
}

#[test]
fn conflicting_access_is_rejected() {
    let mut world = World::new();
    let id = world
        .register_dynamic(ComponentDesc::opaque("x", 4, 4))
        .unwrap();
    assert!(
        world
            .query_dynamic(QueryDesc {
                terms: vec![Access::Read(id), Access::Write(id)],
                ..Default::default()
            })
            .is_err()
    );
    assert!(
        world
            .query_dynamic(QueryDesc {
                terms: vec![Access::Write(id), Access::Write(id)],
                ..Default::default()
            })
            .is_err()
    );
}

component! { pub struct Child { pub parent: Entity } }

#[test]
fn entities_spawned_from_parallel_chunks_get_unique_ids_usable_right_away() {
    let mut world = World::new();
    let parents: Vec<Entity> = (0..n(50_000))
        .map(|i| world.spawn((Pos { x: i as f32 },)))
        .collect();
    // Free some indices so reservations come from both the free list and fresh indices.
    for p in parents.iter().step_by(7) {
        world.despawn(*p);
    }
    world
        .query::<(Entity, &Pos)>()
        .par_for_each_with_commands(&mut world, |cmds, (e, _)| {
            let child = cmds.spawn((Child { parent: e },));
            cmds.insert(child, (Vel { x: 1.0 },));
        });
    let mut seen = HashSet::new();
    let mut children = 0;
    world
        .query::<(Entity, &Child, &Vel)>()
        .for_each(&mut world, |(e, c, _)| {
            assert!(seen.insert(e), "duplicate entity id {e:?}");
            children += 1;
            let _ = c;
        });
    let parents_alive = parents.iter().filter(|p| world.contains(**p)).count();
    assert_eq!(children, parents_alive);
    for e in &seen {
        assert!(
            world
                .get::<Child>(*e)
                .is_some_and(|c| world.contains(c.parent))
        );
    }
    assert_eq!(world.entity_count(), 2 * parents_alive);
}

#[test]
fn a_reserved_entity_exists_only_once_commands_are_applied() {
    let mut world = World::new();
    let mut cmds = world.commands();
    let e = cmds.spawn((Pos { x: 1.0 },));
    assert!(!world.contains(e));
    let other = world.spawn((Pos { x: 2.0 },));
    assert_ne!(other, e);
    cmds.apply(&mut world);
    assert_eq!(world.get::<Pos>(e), Some(&Pos { x: 1.0 }));
    assert_eq!(world.get::<Pos>(other), Some(&Pos { x: 2.0 }));
}

#[test]
fn an_empty_reserved_entity_is_live_once_commands_are_applied() {
    let mut world = World::new();
    let mut cmds = world.commands();
    let e = cmds.spawn_empty();
    assert!(!world.contains(e));
    cmds.apply(&mut world);
    assert!(world.contains(e));
}

#[test]
fn commands_from_parallel_raw_chunks_apply_in_row_order() {
    let mut world = World::new();
    let score = world
        .register_dynamic(ComponentDesc::opaque("script::Score", 4, 4))
        .unwrap();
    for i in 0..n(5_000) {
        world.spawn_raw(&[(score, &i.to_ne_bytes())]).unwrap();
    }
    let mut q = world
        .query_dynamic(QueryDesc {
            terms: vec![Access::Read(score)],
            ..Default::default()
        })
        .unwrap();
    let step = n(5_000) / 5;
    q.par_for_each_chunk_with_commands(&mut world, |cmds, chunk| {
        let col = chunk.columns[0] as *const u32;
        for r in 0..chunk.len {
            let from = unsafe { *col.add(r) };
            if from.is_multiple_of(step) {
                cmds.spawn((Spawned { from },));
            }
        }
    });
    let mut order = Vec::new();
    world
        .query::<(&Spawned,)>()
        .for_each(&mut world, |(s,)| order.push(s.from));
    assert_eq!(order, (0..5).map(|i| i * step).collect::<Vec<_>>());
}

#[test]
fn for_each_chunk_hands_out_typed_slices_of_each_matching_table() {
    let mut world = World::new();
    let a = world.spawn((Pos { x: 1.0 }, Vel { x: 10.0 }));
    let b = world.spawn((Pos { x: 2.0 }, Vel { x: 20.0 }, Frozen {}));
    let c = world.spawn((Pos { x: 3.0 }, Vel { x: 30.0 }));
    world.spawn((Pos { x: 4.0 },));
    let mut q = world.query::<(Entity, &mut Pos, &Vel)>();
    let mut lens = Vec::new();
    let mut seen = Vec::new();
    q.for_each_chunk(&mut world, |(es, ps, vs)| {
        lens.push(es.len());
        for ((e, p), v) in es.iter().zip(ps.iter_mut()).zip(vs) {
            p.x += v.x;
            seen.push(*e);
        }
    });
    lens.sort();
    seen.sort();
    let mut want = vec![a, b, c];
    want.sort();
    assert_eq!((lens, seen), (vec![1, 2], want));
    let xs: Vec<f32> = [a, b, c]
        .iter()
        .map(|&e| world.get::<Pos>(e).unwrap().x)
        .collect();
    assert_eq!(xs, vec![11.0, 22.0, 33.0]);
}

#[test]
fn rows_handed_out_as_mutable_slices_count_as_written() {
    let mut world = World::new();
    let es: Vec<Entity> = (0..3).map(|i| world.spawn((Pos { x: i as f32 },))).collect();
    let id = world.component_id::<Pos>().unwrap();
    let mut cursor = world.track_changes(id);
    let mut changed = world.query::<(&Pos,)>().changed::<Pos>();
    changed.count(&mut world);
    world
        .query::<(&mut Pos,)>()
        .for_each_chunk(&mut world, |(ps,)| assert_eq!(ps.len(), 3));
    assert_eq!(changed.count(&mut world), 3);
    assert_eq!(world.read_changes(&mut cursor).unwrap(), &es[..]);
}

#[test]
fn a_changed_filter_splits_chunks_at_unchanged_rows() {
    let mut world = World::new();
    let es: Vec<Entity> = (0..5).map(|i| world.spawn((Pos { x: i as f32 },))).collect();
    let mut q = world.query::<(&Pos,)>().changed::<Pos>();
    q.count(&mut world);
    for &i in &[1, 2, 4] {
        world.get_mut::<Pos>(es[i]).unwrap().x += 10.0;
    }
    let mut chunks = Vec::new();
    q.for_each_chunk(&mut world, |(ps,)| {
        chunks.push(ps.iter().map(|p| p.x).collect::<Vec<_>>())
    });
    assert_eq!(chunks, vec![vec![11.0, 12.0], vec![14.0]]);
}

#[test]
fn for_each_auto_visits_every_row_once_below_and_above_the_parallel_threshold() {
    for rows in [10, n(100_000)] {
        let mut world = World::new();
        let es: Vec<Entity> = (0..rows)
            .map(|i| world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 })))
            .collect();
        let id = world.component_id::<Pos>().unwrap();
        let mut cursor = world.track_changes(id);
        let mut q = world.query::<(&mut Pos, &Vel)>();
        q.for_each_auto(&mut world, |(mut p, v)| p.x += v.x);
        assert!(
            es.iter()
                .enumerate()
                .all(|(i, &e)| world.get::<Pos>(e).unwrap().x == i as f32 + 1.0)
        );
        assert_eq!(
            world.read_changes(&mut cursor).unwrap(),
            &es[..],
            "rows are logged in row order"
        );
    }
}

#[test]
fn a_parallel_mode_decides_from_the_row_count_and_the_threads() {
    let auto = ParallelMode::Auto { min_rows: 100 };
    assert_eq!(auto.effective(99, 8), ParallelMode::Serial);
    assert_eq!(auto.effective(100, 8), ParallelMode::Parallel);
    assert_eq!(auto.effective(100, 1), ParallelMode::Serial);
    assert_eq!(ParallelMode::Parallel.effective(1, 8), ParallelMode::Parallel);
    assert_eq!(ParallelMode::Serial.effective(1 << 20, 8), ParallelMode::Serial);
}

#[test]
fn serial_and_parallel_runs_of_a_query_write_and_log_the_same() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(8)
        .build()
        .unwrap();
    let run = |mode: ParallelMode| {
        pool.install(|| {
            let mut world = World::new();
            let es: Vec<Entity> = (0..n(20_000))
                .map(|i| match i % 3 {
                    0 => world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 })),
                    _ => world.spawn((Pos { x: i as f32 }, Vel { x: 2.0 }, Frozen {})),
                })
                .collect();
            let id = world.component_id::<Pos>().unwrap();
            let mut cursor = world.track_changes(id);
            let mut q = world.query::<(&mut Pos, &Vel)>();
            let used = q.for_each_mode(&mut world, mode, |(mut p, v)| {
                if (p.x as u32).is_multiple_of(5) {
                    p.x += v.x;
                }
            });
            let xs: Vec<f32> = es.iter().map(|&e| world.get::<Pos>(e).unwrap().x).collect();
            (used, xs, world.read_changes(&mut cursor).unwrap().to_vec())
        })
    };
    let (serial_mode, serial_xs, serial_log) = run(ParallelMode::Serial);
    let (par_mode, par_xs, par_log) = run(ParallelMode::Parallel);
    assert_eq!((serial_mode, par_mode), (ParallelMode::Serial, ParallelMode::Parallel));
    assert!(!serial_log.is_empty());
    assert_eq!((serial_xs, serial_log), (par_xs, par_log));
}
