//! Steady-state work allocates nothing: a kept query's runs, moving an entity between tables
//! it has visited before, and sending events into a full channel.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use luna_ecs::{ChannelDesc, Component, QueryState, Registry, component};

struct Counting;

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.with(|a| a.set(a.get() + 1));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.with(|a| a.set(a.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// Allocations made by this thread while running `f`.
fn allocs(f: impl FnOnce()) -> usize {
    let before = ALLOCS.with(Cell::get);
    f();
    ALLOCS.with(Cell::get) - before
}

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }
component! { pub struct Tag {} }
component! { pub struct Other {} }
component! { pub struct Ping { pub x: u64 } }

fn registry() -> Registry {
    let mut w = Registry::new();
    for i in 0..64 {
        let e = w.spawn((Pos { x: i as f32 }, Vel { x: 1.0 }));
        if i % 2 == 0 {
            w.insert(e, (Tag {},));
        }
        if i % 3 == 0 {
            w.insert(e, (Other {},));
        }
    }
    w
}

fn run(w: &mut Registry, q: &mut QueryState<(&mut Pos, &Vel)>) {
    q.for_each(w, |(mut p, v)| p.x += v.x);
    q.for_each_chunk(w, |(ps, vs)| {
        for (p, v) in ps.iter_mut().zip(vs) {
            p.x += v.x;
        }
    });
    q.count(w);
}

#[test]
fn a_kept_query_allocates_nothing_per_run() {
    let mut w = registry();
    let mut q = w.query::<(&mut Pos, &Vel)>();
    let mut changed = w.query::<(&Pos,)>().changed::<Vel>();
    // Two warm-up runs: a `changed` query's first run matches every row without reading ticks.
    for _ in 0..2 {
        run(&mut w, &mut q);
        changed.count(&mut w);
    }
    let n = allocs(|| {
        run(&mut w, &mut q);
        changed.count(&mut w);
    });
    assert_eq!(n, 0);
}

#[test]
fn moving_between_known_tables_allocates_nothing() {
    let mut w = registry();
    let e = w.spawn((Pos { x: 0.0 },));
    w.insert(e, (Tag {},));
    w.remove::<Tag>(e);
    let n = allocs(|| {
        w.insert(e, (Tag {},));
        w.remove::<Tag>(e);
    });
    assert_eq!(n, 0);
}

#[test]
fn sending_into_a_full_channel_allocates_nothing() {
    let mut w = Registry::new();
    let ch = w
        .register_channel(ChannelDesc {
            record: Ping::descriptor(),
            capacity: 16,
            payload_bytes: 256,
        })
        .unwrap();
    let send = |w: &mut Registry| {
        for i in 0..100u64 {
            w.send_event(ch, &i.to_ne_bytes(), &[1, 2, 3]).unwrap();
        }
    };
    send(&mut w);
    assert_eq!(allocs(|| send(&mut w)), 0);
}
