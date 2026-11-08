//! What the ECS's basic operations cost at 1k and 100k entities in one table, and over 10 and
//! 500 tables, with the write-marking gates asserted.
//!
//! Run with `cargo test --release -p luna-ecs --test cost -- --ignored --nocapture`.

use std::hint::black_box;
use std::time::Instant;

use luna_ecs::{Entity, Schedule, Stage, World, component};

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

fn world(n: usize) -> (World, Vec<Entity>) {
    let mut world = World::new();
    let es = (0..n)
        .map(|i| world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 })))
        .collect();
    (world, es)
}

/// Entities spread over `tables` tables by a distinct tag combination each.
fn fragmented(n: usize, tables: usize) -> World {
    let mut world = World::new();
    let ids: Vec<_> = (0..9)
        .map(|i| {
            world
                .register_dynamic(luna_ecs::ComponentDesc::opaque(&format!("cost::T{i}"), 0, 1))
                .unwrap()
        })
        .collect();
    for i in 0..n {
        let e = world.spawn((Pos { x: i as f32 }, Vel { x: 1.0 }));
        let combo = i % tables;
        let parts: Vec<_> = ids
            .iter()
            .enumerate()
            .filter(|(b, _)| combo & (1 << b) != 0)
            .map(|(_, &id)| (id, &[][..]))
            .collect();
        world.insert_raw(e, &parts).unwrap();
    }
    world
}

struct Row {
    read: f64,
    write: f64,
    write_tracked: f64,
    write_nothing_tracked: f64,
    logged_by_write_nothing: usize,
}

fn passes(n: usize) -> Row {
    let (mut w, es) = world(n);
    let mut rq = w.query::<(&Pos, &Vel)>();
    let read = us(|| {
        let mut sum = 0.0;
        rq.for_each(&mut w, |(p, v)| sum += p.x + v.x);
        black_box(sum);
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

use luna_ecs::Component;

fn tables(n: usize, tables: usize) {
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
fn a_system_writing_100k_rows_by_id_takes_one_tick() {
    let (mut w, es) = world(100_000);
    let mut s = Schedule::new();
    s.add_system(Stage::Update, "writer", move |w: &mut World| {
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
