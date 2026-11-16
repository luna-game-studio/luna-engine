//! Cells are freed when their last reference drops, cycles by the cycle pass, and both at the
//! same points and in the same order on every run and every target.

use std::cell::RefCell;
use std::rc::Rc;

use luna_js::heap::{Accounted, Heap, Kind, Nothing, Ref, References, Trace, Tracer, Value, Weak};

/// The ids of the freed nodes, in the order they were freed.
type Log = Rc<RefCell<Vec<u32>>>;

/// A cell that holds references and writes its id to the log when it is freed.
struct Node {
    id: u32,
    log: Log,
    children: Vec<Value>,
}

impl Drop for Node {
    fn drop(&mut self) {
        self.log.borrow_mut().push(self.id);
    }
}

impl Accounted for Node {
    const SIZE: u64 = 72;
}

impl Trace for Node {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        for child in &self.children {
            tracer.value(child);
        }
    }
}

fn node(heap: &mut Heap, log: &Log, id: u32, children: Vec<Value>) -> Ref<Node> {
    heap.alloc(Node {
        id,
        log: log.clone(),
        children,
    })
}

fn freed(log: &Log) -> Vec<u32> {
    log.borrow().clone()
}

#[test]
fn a_cell_is_freed_when_its_last_reference_drops_and_frees_its_children() {
    let log = Log::default();
    let mut heap = Heap::new();
    let first = node(&mut heap, &log, 1, vec![]);
    let second = node(&mut heap, &log, 2, vec![]);
    let shared = first.clone();
    let parent = node(&mut heap, &log, 3, vec![first.into(), second.into()]);
    assert_eq!(heap.accounted(), 3 * 72);

    let other = parent.clone();
    drop(parent);
    assert_eq!(freed(&log), [], "another reference keeps the cell");
    drop(other);
    // The parent, then the child nothing else holds; the shared child stays.
    assert_eq!(freed(&log), [3, 2]);
    assert_eq!(heap.accounted(), 72);
    assert_eq!(heap.get(&shared).id, 1);
    drop(shared);
    assert_eq!(freed(&log), [3, 2, 1]);
    assert_eq!(heap.accounted(), 0);

    // A chain frees in a loop: as deep as the stack it would overflow by recursion.
    let length = if cfg!(miri) { 2_000 } else { 200_000 };
    let mut head = node(&mut heap, &log, 0, vec![]);
    for id in 1..length {
        head = node(&mut heap, &log, id, vec![head.into()]);
    }
    log.borrow_mut().clear();
    drop(head);
    assert_eq!(freed(&log), (0..length).rev().collect::<Vec<_>>());
    assert_eq!(heap.accounted(), 0);
}

/// Makes `from` refer to `to`.
fn link(heap: &mut Heap, from: &Ref<Node>, to: &Ref<Node>) {
    heap.get_mut(from).children.push(to.clone().into());
}

/// The ids of the nodes `of` refers to.
fn children(heap: &Heap, of: &Ref<Node>) -> Vec<u32> {
    let ids = heap.get(of).children.iter();
    ids.map(|child| heap.get(&child.to_ref::<Node>().unwrap()).id)
        .collect()
}

#[test]
fn a_cycle_of_cells_is_freed_by_the_cycle_pass_and_a_reachable_one_is_kept() {
    let log = Log::default();
    let mut heap = Heap::new();
    // 1 and 2 refer to each other, and 1 to 6; 5 refers to itself. Nothing else holds them.
    let one = node(&mut heap, &log, 1, vec![]);
    let two = node(&mut heap, &log, 2, vec![one.clone().into()]);
    link(&mut heap, &one, &two);
    // 3 and 4 refer to each other, and 3 is held.
    let three = node(&mut heap, &log, 3, vec![]);
    let four = node(&mut heap, &log, 4, vec![three.clone().into()]);
    link(&mut heap, &three, &four);
    let five = node(&mut heap, &log, 5, vec![]);
    link(&mut heap, &five, &five);
    let six = node(&mut heap, &log, 6, vec![]);
    link(&mut heap, &one, &six);
    drop((one, two, four, five, six));
    assert_eq!(freed(&log), [], "no count of a cycle reaches zero");
    assert_eq!(heap.accounted(), 6 * 72);

    heap.collect();
    assert_eq!(freed(&log), [1, 2, 5, 6]);
    assert_eq!(heap.accounted(), 2 * 72);
    assert_eq!(heap.get(&three).id, 3);
    assert_eq!(children(&heap, &three), [4]);

    // Once nothing holds it, the cycle that was kept goes with the next pass.
    drop(three);
    assert_eq!(freed(&log), [1, 2, 5, 6]);
    heap.collect();
    assert_eq!(freed(&log), [1, 2, 5, 6, 3, 4]);
    assert_eq!(heap.accounted(), 0);
}

#[test]
fn a_cycle_reachable_from_a_held_value_survives_every_pass() {
    let log = Log::default();
    let mut heap = Heap::new();
    // 1 → 2 → 3 → 1, 2 → 4, and 5 → 6 → 5 hanging off 4; a value holds 3 and nothing else
    // holds any of them.
    let nodes: Vec<Ref<Node>> = (1..=6)
        .map(|id| node(&mut heap, &log, id, vec![]))
        .collect();
    for (from, to) in [(1, 2), (2, 3), (3, 1), (2, 4), (4, 5), (5, 6), (6, 5)] {
        link(&mut heap, &nodes[from - 1], &nodes[to - 1]);
    }
    let held = Value::from(nodes[2].clone());
    drop(nodes);

    for _ in 0..3 {
        heap.collect();
        assert_eq!(freed(&log), []);
        assert_eq!(heap.accounted(), 6 * 72);
    }
    // Every cell is still what it was.
    let three = held.to_ref::<Node>().unwrap();
    assert_eq!(children(&heap, &three), [1]);
    let one = heap.get(&three).children[0].to_ref::<Node>().unwrap();
    assert_eq!(children(&heap, &one), [2]);
    let two = heap.get(&one).children[0].to_ref::<Node>().unwrap();
    assert_eq!(children(&heap, &two), [3, 4]);
    let four = heap.get(&two).children[1].to_ref::<Node>().unwrap();
    assert_eq!(children(&heap, &four), [5]);
    drop((three, one, four));

    // Cut 2 → 4: what hung off it is a cycle nothing reaches, and the rest stays.
    heap.get_mut(&two).children.pop();
    drop(two);
    assert_eq!(freed(&log), [4], "4 was in no cycle");
    heap.collect();
    assert_eq!(freed(&log), [4, 6, 5]);
    heap.collect();
    assert_eq!(heap.accounted(), 3 * 72);

    drop(held);
    assert_eq!(freed(&log), [4, 6, 5]);
    heap.collect();
    assert_eq!(freed(&log), [4, 6, 5, 1, 2, 3]);
    assert_eq!(heap.accounted(), 0);
}

/// A cell counted as `bytes` more than its own size, which can refer to one cell.
struct Blob {
    bytes: u64,
    next: Value,
}

impl Accounted for Blob {
    const SIZE: u64 = 48;

    fn extra(&self) -> u64 {
        self.bytes
    }
}

impl Trace for Blob {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.next);
    }
}

fn blob(heap: &mut Heap, bytes: u64) -> Ref<Blob> {
    let next = Value::UNDEFINED;
    heap.alloc(Blob { bytes, next })
}

/// Allocates a blob that refers to itself and lets go of it: only a cycle pass frees it.
fn garbage(heap: &mut Heap, bytes: u64) {
    let cell = blob(heap, bytes);
    heap.get_mut(&cell).next = cell.clone().into();
}

#[test]
fn the_cycle_pass_runs_when_the_accounted_size_since_the_last_pass_passes_its_threshold() {
    let mut heap = Heap::new();
    // Below the first threshold of 256 KiB no pass runs, and garbage in cycles stays.
    garbage(&mut heap, 100_000);
    garbage(&mut heap, 100_000);
    assert_eq!((heap.passes(), heap.accounted()), (0, 200_096));
    // The allocation that would pass it (300,144 > 262,144) runs a pass first.
    garbage(&mut heap, 100_000);
    assert_eq!((heap.passes(), heap.accounted()), (1, 100_048));
    // The threshold is 1.5 times what was alive after the pass, and never under 256 KiB:
    // nothing was alive, so the next pass is again at 256 KiB.
    let live = blob(&mut heap, 400_000);
    assert_eq!((heap.passes(), heap.accounted()), (2, 400_048));
    // 400,048 are alive and more than the threshold, so the next allocation runs a pass, which
    // frees nothing and moves the threshold to 600,072.
    garbage(&mut heap, 0);
    assert_eq!((heap.passes(), heap.accounted()), (3, 400_096));
    // 199,928 more bytes stay under it: no pass, and nothing freed.
    for _ in 0..3 {
        garbage(&mut heap, 49_946);
    }
    garbage(&mut heap, 49_946 - 48);
    assert_eq!((heap.passes(), heap.accounted()), (3, 600_024));
    // 48 more reach the threshold without passing it.
    garbage(&mut heap, 0);
    assert_eq!((heap.passes(), heap.accounted()), (3, 600_072));
    // One more cell passes it: the pass frees every cycle and keeps what is held.
    garbage(&mut heap, 0);
    assert_eq!((heap.passes(), heap.accounted()), (4, 400_096));
    assert_eq!(heap.get(&live).bytes, 400_000);

    // A cell that holds nothing never runs a pass, however much is allocated.
    let passes = heap.passes();
    let leaves: Vec<_> = (0..4).map(|_| heap.alloc(Bytes(1_000_000))).collect();
    assert_eq!(heap.passes(), passes);
    assert_eq!(heap.accounted(), 400_096 + 4 * 1_000_040);
    drop(leaves);
    // A pass asked for runs whatever the sizes are, and leaves the threshold where it was.
    heap.collect();
    assert_eq!((heap.passes(), heap.accounted()), (passes + 1, 400_048));
}

/// A cell that holds no reference, counted as its number more than its own size.
struct Bytes(u64);

impl Accounted for Bytes {
    const SIZE: u64 = 40;

    fn extra(&self) -> u64 {
        self.0
    }
}

impl Trace for Bytes {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}
}

#[test]
fn accounted_sizes_are_the_same_on_the_64_bit_and_the_32_bit_layout() {
    // A cell is counted as its size in the 64-bit layout, a 32-byte header and its payload,
    // plus what it says it holds beyond that. Where pointers are 32 bits its own layout is
    // smaller, and the numbers are these all the same.
    assert_eq!((Node::SIZE, Blob::SIZE, Bytes::SIZE), (72, 48, 40));
    if cfg!(target_pointer_width = "64") {
        assert_eq!(size_of::<Node>(), 72 - 32);
        assert_eq!(size_of::<Blob>(), 48 - 32);
    } else {
        assert!(size_of::<Node>() < 72 - 32);
    }

    let log = Log::default();
    let mut heap = Heap::new();
    assert_eq!(heap.accounted(), 0);
    let a = node(&mut heap, &log, 1, vec![]);
    assert_eq!(heap.accounted(), 72);
    let b = blob(&mut heap, 1_000);
    assert_eq!(heap.accounted(), 72 + 1_048);
    let c = heap.alloc(Bytes(10));
    assert_eq!(heap.accounted(), 72 + 1_048 + 50);

    // A payload that grows or shrinks is counted again when the heap is told.
    heap.get_mut(&b).bytes = 5_000;
    assert_eq!(heap.accounted(), 72 + 1_048 + 50);
    heap.reaccount(&b);
    assert_eq!(heap.accounted(), 72 + 5_048 + 50);
    heap.get_mut(&b).bytes = 0;
    heap.reaccount(&b);
    assert_eq!(heap.accounted(), 72 + 48 + 50);

    // A freed cell takes off what it was last counted as.
    heap.get_mut(&b).bytes = 9;
    drop(b);
    assert_eq!(heap.accounted(), 72 + 50);
    drop(c);
    assert_eq!(heap.accounted(), 72);
    drop(a);
    assert_eq!(heap.accounted(), 0);
}

/// Runs a fixed sequence of allocations, links, cuts, drops and cycle passes, and returns the
/// order of the frees with the accounted size after every step.
fn churn() -> (Vec<u32>, Vec<u64>) {
    let log = Log::default();
    let mut heap = Heap::new();
    let mut held: Vec<Option<Ref<Node>>> = (0..12).map(|_| None).collect();
    let mut sizes = Vec::new();
    let mut x = 0x9E37_79B9_7F4A_7C15_u64;
    for step in 0..400_u32 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        // Reduced as 64 bits, so that the indices are the same where `usize` is 32 bits.
        let (i, j) = ((x >> 8) % 12, (x >> 16) % 12);
        let (i, j) = (i as usize, j as usize);
        match x % 5 {
            0 | 1 => held[i] = Some(node(&mut heap, &log, step, vec![])),
            2 => {
                if let (Some(from), Some(to)) = (&held[i], &held[j]) {
                    link(&mut heap, from, to);
                }
            }
            3 => held[i] = None,
            _ => {
                if let Some(from) = &held[i] {
                    heap.get_mut(from).children.pop();
                }
            }
        }
        if step % 40 == 39 {
            heap.collect();
        }
        sizes.push(heap.accounted());
    }
    drop(held);
    heap.collect();
    sizes.push(heap.accounted());
    (freed(&log), sizes)
}

#[test]
fn frees_happen_in_the_same_order_for_the_same_sequence_of_operations() {
    let (order, sizes) = churn();
    assert_eq!(churn(), (order.clone(), sizes.clone()));
    assert_eq!(sizes.last(), Some(&0), "everything is freed in the end");

    // And the order is this one on every target: nothing in it depends on an address or on
    // the width of a pointer.
    let digest = order.iter().fold(0xCBF2_9CE4_8422_2325_u64, |hash, id| {
        (hash ^ u64::from(*id)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    let expected = (
        154,
        &[5, 3, 2, 10, 7, 13, 32, 16][..],
        9_003_456_767_245_952_269,
    );
    assert_eq!((order.len(), &order[..8], digest), expected);
}

#[test]
fn a_heap_dropped_before_its_references_frees_every_payload_and_leaves_them_safe_to_drop() {
    let log = Log::default();
    let mut heap = Heap::new();
    let one = node(&mut heap, &log, 1, vec![]);
    let two = node(&mut heap, &log, 2, vec![one.clone().into()]);
    link(&mut heap, &one, &two);
    let value = Value::from(two);
    let leaf = heap.alloc(Bytes(3));

    drop(heap);
    // The payloads that hold references are gone with the heap, cycle or not. A cell that
    // holds nothing is still read.
    assert_eq!(freed(&log), [1, 2]);
    assert_eq!(leaf.0, 3);
    assert_eq!(value.kind(), Some(Kind::Internal));
    drop((one, value, leaf));
    assert_eq!(freed(&log), [1, 2]);
}

/// A cell that refers to itself and to another, whose `trace` reports the other twice.
struct Twice {
    me: Value,
    other: Value,
}

impl Accounted for Twice {
    const SIZE: u64 = 48;
}

impl Trace for Twice {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.me);
        tracer.value(&self.other);
        tracer.value(&self.other);
    }
}

#[test]
fn a_trace_that_reports_a_reference_twice_costs_a_payload_and_not_memory_safety() {
    let log = Log::default();
    let mut heap = Heap::new();
    let target = node(&mut heap, &log, 1, vec![]);
    let (me, other) = (Value::UNDEFINED, target.clone().into());
    let wrong = heap.alloc(Twice { me, other });
    heap.get_mut(&wrong).me = wrong.clone().into();
    drop(wrong);

    // The cell that reports wrongly is in a cycle nothing reaches. The pass takes two
    // references off a cell that has one from it, so the reference held here is not seen,
    // and that cell's payload is dropped with the cycle.
    heap.collect();
    assert_eq!(freed(&log), [1]);
    assert_eq!(heap.accounted(), 0);
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| heap.get(&target).id));
    assert!(read.is_err(), "a cell without its payload is not read");
    // What still refers to it holds its memory and nothing else, and gives it back.
    assert_eq!(Value::from(target.clone()).kind(), Some(Kind::Internal));
    drop(target);
}

/// A heap that cells of its own can own.
type Shared = Rc<RefCell<Option<Heap>>>;

/// A cell that owns a reference to a cell and, after it, its own heap.
struct Owner {
    child: Value,
    _heap: Shared,
}

impl Accounted for Owner {
    const SIZE: u64 = 48;
}

impl Trace for Owner {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.child);
    }
}

#[test]
fn a_heap_dropped_by_a_cell_that_is_being_freed_drops_each_payload_once() {
    let log = Log::default();
    let shared = Shared::new(RefCell::new(Some(Heap::new())));
    let owner = {
        let mut heap = shared.borrow_mut();
        let heap = heap.as_mut().unwrap();
        let child = node(heap, &log, 1, vec![]).into();
        let _heap = shared.clone();
        heap.alloc(Owner { child, _heap })
    };
    drop(shared);
    // Freeing the owner drops its child, which waits its turn to be freed, and then the
    // heap, which drops every payload it still has: the child's, once.
    drop(owner);
    assert_eq!(freed(&log), [1]);
}

/// A cell that holds nothing the cycle pass follows, but refers to another such cell.
struct Labelled(Option<Ref<Labelled>>);

impl Accounted for Labelled {
    const SIZE: u64 = 40;
}

impl Trace for Labelled {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}
}

#[test]
fn a_cell_that_holds_nothing_frees_the_one_it_refers_to_also_after_its_heap() {
    let mut heap = Heap::new();
    let inner = heap.alloc(Labelled(None));
    let middle = heap.alloc(Labelled(Some(inner)));
    let outer = heap.alloc(Labelled(Some(middle)));
    assert_eq!(heap.accounted(), 3 * 40);
    let other = heap.alloc(Labelled(None));
    drop(other);
    assert_eq!(heap.accounted(), 3 * 40);

    // The last cells of a dropped heap free each other, and the heap's state once.
    drop(heap);
    assert!(outer.0.as_ref().is_some_and(|middle| middle.0.is_some()));
    drop(outer);

    // And while the heap is there, the cells are given back to it.
    let mut heap = Heap::new();
    let inner = heap.alloc(Labelled(None));
    let outer = heap.alloc(Labelled(Some(inner)));
    drop(outer);
    assert_eq!(heap.accounted(), 0);
}

/// A cell that reports its references as weak.
struct Watcher(Vec<Ref<Node>>);

impl Accounted for Watcher {
    const SIZE: u64 = 56;
}

impl Trace for Watcher {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        self.0.iter().for_each(|cell| tracer.weak(cell));
    }
}

#[test]
fn a_reference_reported_as_weak_does_not_keep_a_cell_through_a_pass() {
    let log = Log::default();
    let mut heap = Heap::new();
    let held = node(&mut heap, &log, 1, vec![]);
    let alone = node(&mut heap, &log, 2, vec![]);
    // A cycle that reaches a watched cell, and is reached by nothing else.
    let watched = node(&mut heap, &log, 3, vec![]);
    let cycle = node(&mut heap, &log, 4, vec![watched.clone().into()]);
    link(&mut heap, &watched, &cycle);
    // What a held cell refers to stays, watched or not.
    let child = node(&mut heap, &log, 5, vec![]);
    link(&mut heap, &held, &child);
    let watcher = heap.alloc(Watcher(vec![held.clone(), alone, watched, child]));
    drop(cycle);

    // Until a pass, a weak reference keeps a cell like any other.
    assert_eq!(freed(&log), []);
    assert!(heap.get(&watcher).0.iter().all(Ref::has_payload));

    heap.collect();
    assert_eq!(freed(&log), [2, 3, 4]);
    let alive = |heap: &Heap| -> Vec<bool> {
        let watched = heap.get(&watcher).0.iter();
        watched.map(Ref::has_payload).collect()
    };
    assert_eq!(alive(&heap), [true, false, false, true]);
    assert_eq!(heap.get(&heap.get(&watcher).0[3]).id, 5);

    // The holder gives back what it finds freed; the rest goes with its last reference.
    heap.get_mut(&watcher).0.retain(Ref::has_payload);
    drop(held);
    assert_eq!(
        freed(&log),
        [2, 3, 4],
        "the watcher's reference still counts"
    );
    heap.collect();
    assert_eq!(freed(&log), [2, 3, 4, 1, 5]);
    assert_eq!(alive(&heap), [false, false]);
    drop(watcher);
    assert_eq!(heap.accounted(), 0);
}

/// What a weak map is to the heap: entries whose key is held weakly and whose value is
/// kept only while the key lives.
struct Table(Vec<(Weak, Value)>);

impl Accounted for Table {
    const SIZE: u64 = 56;
}

impl Trace for Table {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        for (key, value) in &self.0 {
            tracer.ephemeron(key, value);
        }
    }
}

fn table(heap: &mut Heap, entries: Vec<(&Ref<Node>, Value)>) -> Ref<Table> {
    let entries = entries.into_iter().map(|(key, value)| {
        let key = heap.downgrade(&key.clone().into()).expect("a cell");
        (key, value)
    });
    let entries = entries.collect();
    heap.alloc(Table(entries))
}

#[test]
fn a_weak_map_value_reachable_only_through_its_dead_key_is_freed() {
    let log = Log::default();
    let mut heap = Heap::new();
    let key = node(&mut heap, &log, 1, vec![]);
    // The value refers to its key: a cycle through the table only.
    let value = node(&mut heap, &log, 2, vec![key.clone().into()]);
    let map = table(&mut heap, vec![(&key, value.into())]);
    let id = heap.get(&map).0[0].0.id();
    drop(key);
    assert_eq!(freed(&log), [], "the value's reference keeps the key");
    heap.collect();
    assert_eq!(freed(&log), [1, 2]);
    assert_eq!(heap.take_died(), [id]);
    let entry = &heap.get(&map).0[0];
    assert!(!entry.0.is_alive() && entry.0.upgrade().is_none());
    heap.get_mut(&map).0.clear();
    drop(map);
    assert_eq!(heap.accounted(), 0);
}

#[test]
fn a_weak_map_entry_whose_key_lives_keeps_its_value_alive_through_a_cycle_pass() {
    let log = Log::default();
    let mut heap = Heap::new();
    let key = node(&mut heap, &log, 1, vec![]);
    // The value refers to its key, and only the table refers to the value.
    let value = node(&mut heap, &log, 2, vec![key.clone().into()]);
    let map = table(&mut heap, vec![(&key, value.into())]);
    heap.collect();
    assert_eq!(freed(&log), [], "the live key keeps its value");
    assert!(heap.take_died().is_empty());
    drop(key);
    assert_eq!(freed(&log), [], "the value's reference keeps the key");
    heap.collect();
    assert_eq!(freed(&log), [1, 2]);
    heap.get_mut(&map).0.clear();
    drop(map);
    assert_eq!(heap.accounted(), 0);
}

#[test]
fn ephemeron_chains_resolve_to_a_fixed_point() {
    let log = Log::default();
    let mut heap = Heap::new();
    // a -> (map one) -> b -> (map two) -> c, and the maps listed before what they hold, so
    // that one sweep in list order would not see the chain.
    let (a, b, c) = (
        node(&mut heap, &log, 1, vec![]),
        node(&mut heap, &log, 2, vec![]),
        node(&mut heap, &log, 3, vec![]),
    );
    let two = table(&mut heap, vec![(&b, c.clone().into())]);
    let one = table(&mut heap, vec![(&a, b.clone().into())]);
    let maps = node(&mut heap, &log, 4, vec![two.into(), one.into()]);
    drop((b, c));
    heap.collect();
    assert_eq!(freed(&log), [], "a lives, so b, so c");
    drop(a);
    heap.collect();
    let mut gone = freed(&log);
    gone.sort();
    assert_eq!(gone, [1, 2, 3]);
    drop(maps);
    assert_eq!(heap.accounted(), 0);
}

#[test]
fn a_weak_set_drops_an_entry_when_its_key_is_freed_by_reference_count() {
    let log = Log::default();
    let mut heap = Heap::new();
    let key = node(&mut heap, &log, 1, vec![]);
    let set = table(&mut heap, vec![(&key, Value::UNDEFINED)]);
    let weak = heap.get(&set).0[0].0.clone();
    assert_eq!(
        weak.upgrade().map(|value| value.bits()),
        Some(Value::from(key.clone()).bits())
    );
    drop(key);
    // No pass: the count reached zero, so the key is freed at once and its death reported.
    assert_eq!(freed(&log), [1]);
    assert_eq!(heap.passes(), 0);
    assert_eq!(heap.take_died(), [weak.id()]);
    assert!(!weak.is_alive());
    assert!(heap.take_died().is_empty(), "each death is reported once");
    heap.get_mut(&set).0.clear();
    drop((weak, set));
    assert_eq!(heap.accounted(), 0);
}

#[test]
fn a_weak_reference_outlives_its_heap_and_its_cell() {
    let log = Log::default();
    let mut heap = Heap::new();
    let key = node(&mut heap, &log, 1, vec![]);
    let weak = heap.downgrade(&key.clone().into()).unwrap();
    let again = weak.clone();
    drop(heap);
    assert_eq!(freed(&log), [1]);
    assert!(weak.upgrade().is_none());
    drop((key, weak));
    assert!(!again.is_alive());
}
