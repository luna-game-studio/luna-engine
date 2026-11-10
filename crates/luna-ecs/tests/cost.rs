//! What the ECS's basic operations cost at 1k and 100k entities in one table, and over 10 and
//! 500 tables, with the write-marking, query, structural-change, event and command gates asserted.
//!
//! Run with `cargo test --release -p luna-ecs --test cost -- --ignored --nocapture`. On a hybrid
//! CPU, run the test binary under `taskset` on the performance cores: efficiency cores take
//! about 1.8x as long and miss the gates.

use std::hint::black_box;
use std::time::Instant;

use luna_ecs::{Component, Entity, Registry, Schedule, Stage, component};

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }
component! { pub struct Tag {} }
component! { pub struct Ping { pub x: u64 } }

const RUNS: usize = 41;

/// Median microseconds of `RUNS` calls of `f`, after a few warm-up calls.
fn us(mut f: impl FnMut()) -> f64 {
    for _ in 0..5 {
        f();
    }
    let mut v: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    v.sort_by(f64::total_cmp);
    v[RUNS / 2]
}

fn registry(n: usize) -> (Registry, Vec<Entity>) {
    let mut registry = Registry::new();
    let es = (0..n)
        .map(|i| registry.spawn((Pos { x: i as f32 }, Vel { x: 1.0 })))
        .collect();
    (registry, es)
}

/// Entities spread over `tables` tables by a distinct tag combination each.
fn fragmented(n: usize, tables: usize) -> Registry {
    let mut registry = Registry::new();
    let ids: Vec<_> = (0..9)
        .map(|i| {
            registry
                .register_dynamic(luna_ecs::ComponentDesc::opaque(format!("cost::T{i}"), 0, 1))
                .unwrap()
        })
        .collect();
    for i in 0..n {
        let e = registry.spawn((Pos { x: i as f32 }, Vel { x: 1.0 }));
        let combo = i % tables;
        let parts: Vec<_> = ids
            .iter()
            .enumerate()
            .filter(|(b, _)| combo & (1 << b) != 0)
            .map(|(_, &id)| (id, &[][..]))
            .collect();
        registry.insert_raw(e, &parts).unwrap();
    }
    registry
}

struct Row {
    read: f64,
    write: f64,
    write_tracked: f64,
    write_nothing_tracked: f64,
    logged_by_write_nothing: usize,
}

fn passes(n: usize) -> Row {
    let (mut w, es) = registry(n);
    let mut rq = w.query::<(&Pos, &Vel)>();
    let read = us(|| {
        rq.for_each(&mut w, |(p, v)| {
            black_box(p.x + v.x);
        });
    });
    let mut wq = w.query::<(&mut Pos, &Vel)>();
    let write = us(|| wq.for_each(&mut w, |(mut p, v)| p.x += v.x));
    let par = us(|| wq.par_for_each(&mut w, |(mut p, v)| p.x += v.x));

    let id = w.component_id::<Pos>().unwrap();
    let mut cursor = w.track_changes(id);
    let write_tracked = us(|| {
        wq.for_each(&mut w, |(mut p, v)| p.x += v.x);
        black_box(w.read_changes(&mut cursor).map(<[_]>::len));
    });
    let mut logged = 0;
    let write_nothing_tracked = us(|| {
        wq.for_each(&mut w, |(p, v)| {
            black_box(p.x + v.x);
        });
        logged += w.read_changes(&mut cursor).map_or(usize::MAX, <[_]>::len);
    });

    let get = us(|| {
        for &e in &es {
            black_box(w.get::<Pos>(e));
        }
    });
    let get_mut = us(|| {
        for &e in &es {
            w.get_mut::<Pos>(e).unwrap().x += 1.0;
        }
        black_box(w.read_changes(&mut cursor).map(<[_]>::len));
    });

    let ch = w
        .register_channel(luna_ecs::ChannelDesc {
            record: Ping::descriptor(),
            capacity: n as u32,
            payload_bytes: 0,
        })
        .unwrap();
    let send = us(|| {
        for i in 0..n as u64 {
            w.send_event(ch, &i.to_ne_bytes(), &[]).unwrap();
        }
    });
    let tag_commands = us(|| {
        let mut cmds = w.commands();
        for &e in &es {
            cmds.insert(e, (Tag {},));
        }
        cmds.apply(&mut w);
        let mut cmds = w.commands();
        for &e in &es {
            cmds.remove::<Tag>(e);
        }
        cmds.apply(&mut w);
    });
    let tag_direct = us(|| {
        for &e in &es {
            w.insert(e, (Tag {},));
        }
        for &e in &es {
            w.remove::<Tag>(e);
        }
    });
    println!(
        "{n:>7} | write {write:9.1} | read {read:9.1} | par {par:9.1} | write, log {write_tracked:9.1} | \
         writes nothing, log {write_nothing_tracked:9.1} | get {get:9.1} | get_mut, log {get_mut:9.1} | \
         send_event {send:9.1} | tag via commands {tag_commands:9.1} | tag direct {tag_direct:9.1}"
    );
    Row {
        read,
        write,
        write_tracked,
        write_nothing_tracked,
        logged_by_write_nothing: logged,
    }
}

fn tables(n: usize, tables: usize) -> f64 {
    let mut w = fragmented(n, tables);
    let mut q = w.query::<(&mut Pos, &Vel)>();
    let serial = us(|| q.for_each(&mut w, |(mut p, v)| p.x += v.x));
    let par = us(|| q.par_for_each(&mut w, |(mut p, v)| p.x += v.x));
    let mut changed = w.query::<(&Pos,)>().changed::<Vel>();
    changed.count(&mut w);
    let unchanged = us(|| {
        black_box(changed.count(&mut w));
    });
    println!(
        "{n:>7} in {tables:>3} tables | for_each {serial:7.1} | par_for_each {par:7.1} | changed, none {unchanged:7.1}"
    );
    serial
}

/// `for_each_auto` over `n` rows of one table as a multiple of `for_each`.
fn auto_vs_serial(n: usize) -> f64 {
    let (mut w, _) = registry(n);
    let mut q = w.query::<(&mut Pos, &Vel)>();
    let serial = us(|| q.for_each(&mut w, |(mut p, v)| p.x += v.x));
    let auto = us(|| q.for_each_auto(&mut w, |(mut p, v)| p.x += v.x));
    let chunk = us(|| {
        q.for_each_chunk(&mut w, |(ps, vs)| {
            for (p, v) in ps.iter_mut().zip(vs) {
                p.x += v.x;
            }
        })
    });
    println!(
        "{n:>7} | for_each {serial:9.1} | for_each_auto {auto:9.1} | for_each_chunk {chunk:9.1}"
    );
    auto / serial
}

/// Nanoseconds per insert-then-remove of a tag, direct calls, over `n` entities.
fn tag_pair_ns(n: usize) -> f64 {
    let (mut w, es) = registry(n);
    us(|| {
        for &e in &es {
            w.insert(e, (Tag {},));
        }
        for &e in &es {
            w.remove::<Tag>(e);
        }
    }) * 1e3
        / n as f64
}

/// Nanoseconds per `send_event` of an 8-byte record into a channel that keeps `n` events.
fn send_ns(n: usize) -> f64 {
    let mut w = Registry::new();
    let ch = w
        .register_channel(luna_ecs::ChannelDesc {
            record: Ping::descriptor(),
            capacity: n as u32,
            payload_bytes: 0,
        })
        .unwrap();
    us(|| {
        for i in 0..n as u64 {
            w.send_event(ch, &i.to_ne_bytes(), &[]).unwrap();
        }
    }) * 1e3
        / n as f64
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn cost_of_ecs_operations() {
    println!("median µs per pass over {RUNS} runs");
    passes(1_000);
    let big = passes(100_000);
    tables(10_000, 10);
    tables(10_000, 500);

    let ratio = big.write_nothing_tracked / big.read;
    println!(
        "100k: write {:.2}x read, write with log {:.2}x, writes nothing with log {ratio:.2}x",
        big.write / big.read,
        big.write_tracked / big.read
    );
    assert_eq!(
        big.logged_by_write_nothing, 0,
        "a writing pass that writes nothing logs no entries"
    );
    assert!(
        ratio <= 1.3,
        "a writing pass that writes nothing costs {ratio:.2}x the read pass (gate 1.3x)"
    );
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn query_structure_and_event_costs_meet_their_gates() {
    let fragmented = tables(10_000, 500);
    let auto = auto_vs_serial(1_000);
    auto_vs_serial(100_000);
    let tag = tag_pair_ns(10_000);
    let send = send_ns(10_000);
    println!(
        "500 tables for_each {fragmented:.1} µs | for_each_auto at 1k {auto:.2}x serial | \
         tag insert+remove {tag:.1} ns | send_event {send:.1} ns"
    );
    assert!(
        fragmented <= 40.0,
        "for_each over 500 tables takes {fragmented:.1} µs (gate 40 µs)"
    );
    assert!(
        auto <= 1.1,
        "for_each_auto at 1k rows costs {auto:.2}x for_each (gate 1.1x)"
    );
    assert!(
        tag <= 60.0,
        "inserting then removing a tag takes {tag:.1} ns (gate 60 ns)"
    );
    assert!(
        send <= 15.0,
        "sending an event takes {send:.1} ns (gate 15 ns)"
    );
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn a_system_writing_100k_rows_by_id_takes_one_tick() {
    let (mut w, es) = registry(100_000);
    let mut s = Schedule::new();
    s.add_system(Stage::Update, "writer", move |w: &mut Registry| {
        for &e in &es {
            w.get_mut::<Pos>(e).unwrap().x += 1.0;
        }
    });
    s.run(&mut w);
    let before = w.change_tick();
    let start = Instant::now();
    s.run(&mut w);
    let took = start.elapsed().as_secs_f64() * 1e6;
    let ticks = w.change_tick().wrapping_sub(before);
    println!("100k get_mut in one system: {took:.1} µs, {ticks} tick(s)");
    assert_eq!(ticks, 1);
}

/// Nanoseconds per entity of (commands, direct) for inserting then removing a tag on `n`
/// entities, and for spawning then despawning `n` entities with two components.
fn command_and_direct_ns(n: usize) -> [(f64, f64); 2] {
    let (mut w, es) = registry(n);
    let tag_commands = us(|| {
        let mut cmds = w.commands();
        for &e in &es {
            cmds.insert(e, (Tag {},));
        }
        cmds.apply(&mut w);
        let mut cmds = w.commands();
        for &e in &es {
            cmds.remove::<Tag>(e);
        }
        cmds.apply(&mut w);
    });
    let tag_direct = us(|| {
        for &e in &es {
            w.insert(e, (Tag {},));
        }
        for &e in &es {
            w.remove::<Tag>(e);
        }
    });
    let mut spawned = Vec::with_capacity(n);
    let spawn_commands = us(|| {
        let mut cmds = w.commands();
        for i in 0..n {
            spawned.push(cmds.spawn((Pos { x: i as f32 }, Vel { x: 1.0 })));
        }
        cmds.apply(&mut w);
        for e in spawned.drain(..) {
            w.despawn(e);
        }
    });
    let spawn_direct = us(|| {
        for i in 0..n {
            spawned.push(w.spawn((Pos { x: i as f32 }, Vel { x: 1.0 })));
        }
        for e in spawned.drain(..) {
            w.despawn(e);
        }
    });
    let ns = |t: f64| t * 1e3 / n as f64;
    [
        (ns(tag_commands), ns(tag_direct)),
        (ns(spawn_commands), ns(spawn_direct)),
    ]
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn commands_cost_at_most_direct_calls_plus_20_percent() {
    let [(tag, tag_direct), (spawn, spawn_direct)] = command_and_direct_ns(10_000);
    println!(
        "per entity: tag insert+remove via commands {tag:.1} ns, direct {tag_direct:.1} ns | \
         spawn+despawn via commands {spawn:.1} ns, direct {spawn_direct:.1} ns"
    );
    assert!(
        tag <= 1.2 * tag_direct,
        "a tag insert+remove through commands costs {:.2}x the direct calls (gate 1.2x)",
        tag / tag_direct
    );
    assert!(
        spawn <= 1.2 * spawn_direct,
        "a spawn+despawn through commands costs {:.2}x the direct calls (gate 1.2x)",
        spawn / spawn_direct
    );
}
