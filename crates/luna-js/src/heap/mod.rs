//! The engine's memory: values, cells with their reference counts, the cycle pass and the
//! accounted size. Every `unsafe` block of the crate is in this module.
//!
//! A cell is one allocation: a header (its count, its type, its heap, its accounted size) and
//! a payload of some type that implements [`Trace`]. A [`Ref`] or a [`Value`] that refers to
//! a cell owns one of its counts. When the last is given back the cell is freed at once, and
//! what it referred to with it. Cells that refer to each other in a cycle never reach zero:
//! the cycle pass ([`Heap::collect`]) finds and frees them, as QuickJS does, from the counts
//! and the cells' contents alone, with no set of roots.
//!
//! The rest of the crate is safe code, so nothing here trusts it to be right: a `Trace` that
//! names too few or too many children, or a payload whose `Drop` keeps a reference, leaks
//! memory or leaves a cell without its payload, and reaching such a cell panics.

mod bytes;
mod value;

use crate::limits::CELLS_PER_UNIT;
use std::alloc::{Layout, dealloc};
use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::ops::Deref;
use std::ptr::{self, NonNull};

pub use bytes::{External, SharedBlock};
pub use value::{Value, layout};

/// The accounted size past which the first cycle pass runs, and the least the threshold is
/// set to after one: QuickJS's first threshold.
const FIRST_THRESHOLD: u64 = 256 * 1024;

/// What a cell is, for code that does not know the type of its payload.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A string.
    String,
    /// A symbol.
    Symbol,
    /// An object.
    Object,
    /// A BigInt.
    BigInt,
    /// A cell no script sees.
    Internal,
}

/// The size a cell is counted as, for memory caps and for the cycle pass's trigger: the same
/// number on every target, whatever the target's own layout is.
pub trait Accounted {
    /// The cell's size in the 64-bit layout, its header included. A 64-bit build refuses to
    /// compile an allocation whose `SIZE` is not that; a 32-bit build counts the same number.
    const SIZE: u64;

    /// What this cell holds beyond `SIZE`, in bytes that do not depend on the target: a
    /// string's code units, an object's slots. [`Heap::reaccount`] reads it again after the
    /// payload has grown or shrunk.
    fn extra(&self) -> u64 {
        0
    }
}

/// A type of cell payload: its kind, whether it can hold references, and which it holds.
pub trait Trace: Accounted + 'static {
    /// [`References`] when a cell of this type can refer to cells, else [`Nothing`].
    type Holds: Holds;

    /// What kind of cell this is.
    const KIND: Kind;

    /// Tells `tracer` every reference to a cell the payload owns, each once.
    fn trace(&self, tracer: &mut Tracer<'_>);

    /// Whether a cell of this type can be copied into another heap: [`Trace::copy`] is
    /// written for it.
    const COPIES: bool = false;

    /// Whether a cell of this type that a template holds can be shared by its copies
    /// instead of copied: it refers to no cell, nothing changes it once [`Trace::share`]
    /// ran, and it can be read on several threads at once.
    const SHARES: bool = false;

    /// Readies the payload to be shared: fills in what it would compute when first asked.
    fn share(&self) {}

    /// A copy of the payload for another heap, each reference to a cell made by `copier`.
    /// Called only for a type whose `COPIES` is true; it reads the payload and changes
    /// nothing, since other threads may copy the same cell at once.
    fn copy(&self, copier: &mut Copier<'_>) -> Self
    where
        Self: Sized,
    {
        let _ = copier;
        unreachable!("a cell of a type that is not copied was copied")
    }
}

/// What the cells of a type can hold: [`References`] or [`Nothing`].
pub trait Holds: sealed::Sealed {}

/// For [`Trace::Holds`]: the cells can refer to cells. Their payload is reached through their
/// heap ([`Heap::get`], [`Heap::get_mut`]), and the cycle pass walks them.
pub struct References;

/// For [`Trace::Holds`]: the cells refer to no cell that holds references (a symbol may refer
/// to its description, a string) and are not replaced once allocated. Their payload is read
/// through a [`Ref`] alone, and the cycle pass never looks at them.
pub struct Nothing;

impl Holds for References {}
impl Holds for Nothing {}

mod sealed {
    pub trait Sealed {
        const LEAF: bool;
    }
    impl Sealed for super::References {
        const LEAF: bool = false;
    }
    impl Sealed for super::Nothing {
        const LEAF: bool = true;
    }
}

/// How a payload holds a reference it reports.
#[derive(Clone, Copy)]
enum Edge {
    /// The reference keeps the cell.
    Strong,
    /// The reference is counted but does not keep the cell.
    Weak,
    /// The reference keeps the cell while the cell of this key lives.
    Ephemeron(NonNull<Header>),
}

/// What [`Trace::trace`] reports a payload's references to.
pub struct Tracer<'a> {
    /// Takes a reference and how it is held.
    visit: &'a mut dyn FnMut(NonNull<Header>, Edge),
}

impl Tracer<'_> {
    /// Reports `value`, if it refers to a cell.
    pub fn value(&mut self, value: &Value) {
        if let Some(header) = value.header() {
            (self.visit)(header, Edge::Strong);
        }
    }

    /// Reports `cell`.
    pub fn cell<T: Trace>(&mut self, cell: &Ref<T>) {
        (self.visit)(cell.cell.cast(), Edge::Strong);
    }

    /// Reports `cell` as held weakly: the reference does not keep the cell. A cycle pass
    /// frees a cell that only such references and cycles reach, and the holder then finds
    /// it without its payload ([`Ref::has_payload`]) and gives its reference back.
    pub fn weak<T: Trace>(&mut self, cell: &Ref<T>) {
        (self.visit)(cell.cell.cast(), Edge::Weak);
    }

    /// Reports `value` as kept only while the cell `key` refers to lives: an entry of a weak
    /// map. A cycle pass keeps the value when the key is kept by anything else, and frees it
    /// with its key otherwise.
    pub fn ephemeron(&mut self, key: &Weak, value: &Value) {
        if let Some(header) = value.header() {
            (self.visit)(header, Edge::Ephemeron(key.cell));
        }
    }
}

/// A reference to a cell that does not keep its payload: the payload goes when the last
/// [`Ref`] or [`Value`] does, or when a cycle pass finds nothing else keeps it. The cell's
/// memory stays while a `Weak` refers to it, so [`Weak::id`] names no other cell meanwhile.
pub struct Weak {
    cell: NonNull<Header>,
    inner: NonNull<Inner>,
}

impl Weak {
    fn header(&self) -> &Header {
        // SAFETY: a cell is not deallocated while a `Weak` refers to it: its count is kept
        // above zero, by its references or, once its payload is gone, by its heap's state.
        unsafe { self.cell.as_ref() }
    }

    /// Whether the cell still has its payload.
    pub fn is_alive(&self) -> bool {
        !self.header().heap.get().is_null()
    }

    /// The cell as a value, while it has its payload.
    pub fn upgrade(&self) -> Option<Value> {
        if !self.is_alive() {
            return None;
        }
        self.header().retain();
        Some(Value::from_cell(self.cell))
    }

    /// What tells this cell from every other while a `Weak` refers to it: its address.
    pub fn id(&self) -> usize {
        self.cell.as_ptr().addr()
    }

    fn state(&self) -> &Inner {
        // SAFETY: a heap's state is not freed while a `Weak` of it exists (`Inner::close`).
        unsafe { self.inner.as_ref() }
    }
}

impl Clone for Weak {
    fn clone(&self) -> Weak {
        self.state().weaken(self.cell);
        Weak {
            cell: self.cell,
            inner: self.inner,
        }
    }
}

impl Drop for Weak {
    fn drop(&mut self) {
        let state = self.state();
        let last = {
            let mut weaks = state.weaks.borrow_mut();
            let count = weaks
                .get_mut(&self.cell)
                .expect("a weak reference is counted");
            *count -= 1;
            let last = *count == 0;
            if last {
                weaks.remove(&self.cell);
            }
            last
        };
        state.weak_total.set(state.weak_total.get() - 1);
        if last && !self.is_alive() {
            // SAFETY: the count the state took when the payload went (`unlink`), given back
            // once, by the last `Weak`.
            unsafe { release(self.cell) };
        }
        // SAFETY: allocated; not used after this.
        unsafe { Inner::close(self.inner) };
    }
}

/// What every cell starts with. 32 bytes in the 64-bit layout.
#[repr(C)]
struct Header {
    /// How many `Ref`s and `Value`s refer to the cell, plus one while the heap itself keeps
    /// the cell allocated (a free or a cycle pass in progress).
    count: Cell<u32>,
    /// Where the cell is in its heap's list of cells that hold references.
    index: Cell<u32>,
    vtable: &'static VTable,
    /// The heap that counts the cell; null once the payload is dropped.
    heap: Cell<*const Inner>,
    /// What the heap counts the cell as.
    size: Cell<u64>,
}

/// What the heap knows of a payload's type without naming it.
struct VTable {
    type_id: TypeId,
    kind: Kind,
    leaf: bool,
    /// The layout of the whole cell.
    layout: Layout,
    drop_payload: unsafe fn(NonNull<Header>),
    trace: unsafe fn(NonNull<Header>, &mut Tracer<'_>),
    copies: bool,
    copy: unsafe fn(NonNull<Header>, NonNull<Header>, &mut Copier<'_>),
    shares: bool,
    share: unsafe fn(NonNull<Header>),
    name: fn() -> &'static str,
}

/// A header and its payload: what a `Ref` and a `Value` point to. The header comes first, so
/// a pointer to the cell is a pointer to its header.
#[repr(C)]
struct CellBox<T> {
    header: Header,
    payload: T,
}

struct VTableOf<T>(PhantomData<T>);

impl<T: Trace> VTableOf<T> {
    const VTABLE: &'static VTable = &VTable {
        type_id: TypeId::of::<T>(),
        kind: T::KIND,
        leaf: <T::Holds as sealed::Sealed>::LEAF,
        layout: Layout::new::<CellBox<T>>(),
        drop_payload: drop_payload::<T>,
        trace: trace_payload::<T>,
        copies: T::COPIES,
        copy: copy_payload::<T>,
        shares: T::SHARES,
        share: share_payload::<T>,
        name: std::any::type_name::<T>,
    };
}

/// Readies the payload of `cell` to be shared.
///
/// # Safety
/// `cell` is a cell of payload type `T` with its payload, which nothing borrows mutably.
unsafe fn share_payload<T: Trace>(cell: NonNull<Header>) {
    // SAFETY: as the caller says.
    unsafe { (*cell.cast::<CellBox<T>>().as_ptr()).payload.share() }
}

/// Writes the copy of `from`'s payload into `to`.
///
/// # Safety
/// `from` is a cell of payload type `T` with its payload, which nothing changes while the
/// copy is made; `to` is a cell of the same type whose payload is not written yet.
unsafe fn copy_payload<T: Trace>(
    from: NonNull<Header>,
    to: NonNull<Header>,
    copier: &mut Copier<'_>,
) {
    // SAFETY: as the caller says; the copy reads the payload through a shared reference.
    // The copy is counted as its own size, which its lists' capacities may make another.
    unsafe {
        let payload = (*from.cast::<CellBox<T>>().as_ptr()).payload.copy(copier);
        let size = T::SIZE + payload.extra();
        ptr::write(
            &raw mut (*to.cast::<CellBox<T>>().as_ptr()).payload,
            payload,
        );
        let header = to.as_ref();
        let state = &*header.heap.get();
        state
            .accounted
            .set(state.accounted.get() - header.size.get() + size);
        header.size.set(size);
    }
}

/// Drops the payload in place.
///
/// # Safety
/// `header` is the header of an allocated cell of payload type `T` whose payload has not
/// been dropped and that nothing borrows.
unsafe fn drop_payload<T>(header: NonNull<Header>) {
    // SAFETY: the header is the first field of the `CellBox<T>` the caller describes, so the
    // cast names that cell, and its payload is initialised and unborrowed.
    unsafe { ptr::drop_in_place(&raw mut (*header.cast::<CellBox<T>>().as_ptr()).payload) }
}

/// Calls the payload's `trace`.
///
/// # Safety
/// `header` is the header of an allocated cell of payload type `T` whose payload has not
/// been dropped and that nothing borrows mutably.
unsafe fn trace_payload<T: Trace>(header: NonNull<Header>, tracer: &mut Tracer<'_>) {
    // SAFETY: as in `drop_payload`; a shared borrow is all `trace` takes.
    unsafe {
        (*header.cast::<CellBox<T>>().as_ptr())
            .payload
            .trace(tracer)
    }
}

/// The count of a shared cell, which no reference changes and which is never freed.
const SHARED: u32 = u32::MAX;

impl Header {
    /// Takes one more count; none of a shared cell.
    #[inline(always)]
    fn retain(&self) {
        let count = self.count.get();
        if count == SHARED {
            return;
        }
        let count = count.checked_add(1).filter(|count| *count != SHARED);
        self.count
            .set(count.expect("fewer than 2^32 - 1 references to one cell"));
    }
}

/// An owning reference to a cell whose payload is a `T`.
pub struct Ref<T: Trace> {
    cell: NonNull<CellBox<T>>,
    _owns: PhantomData<CellBox<T>>,
}

impl<T: Trace> Ref<T> {
    fn header(&self) -> &Header {
        // SAFETY: the `Ref` owns a count, so the cell is allocated, and a header is only ever
        // borrowed shared.
        unsafe { &(*self.cell.as_ptr()).header }
    }
}

impl<T: Trace> Ref<T> {
    /// Whether both refer to the same cell.
    pub fn ptr_eq(&self, other: &Ref<T>) -> bool {
        self.cell == other.cell
    }

    /// Whether `value` refers to this cell.
    pub fn is(&self, value: &Value) -> bool {
        value.header() == Some(self.cell.cast())
    }

    /// Whether the cell still has its payload: a cycle pass may have freed it under a
    /// reference its holder reports as weak.
    pub fn has_payload(&self) -> bool {
        !self.header().heap.get().is_null()
    }

    /// How many references the cell has, this one included.
    pub fn count(&self) -> u32 {
        self.header().count.get()
    }
}

impl<T: Trace> Clone for Ref<T> {
    fn clone(&self) -> Ref<T> {
        self.header().retain();
        Ref {
            cell: self.cell,
            _owns: PhantomData,
        }
    }
}

impl<T: Trace> Drop for Ref<T> {
    fn drop(&mut self) {
        // SAFETY: the `Ref` owns a count on an allocated cell, and gives it back once.
        unsafe { release(self.cell.cast()) }
    }
}

impl<T: Trace<Holds = Nothing>> Deref for Ref<T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: the `Ref` owns a count, so the cell is allocated. A cell that holds nothing
        // keeps its payload until its count is zero (no cycle pass drops it earlier), and no
        // `&mut` to it exists: `Heap::get_mut` takes cells that hold references only.
        unsafe { &(*self.cell.as_ptr()).payload }
    }
}

impl<T: Trace> From<Ref<T>> for Value {
    /// The value owns the count the `Ref` owned.
    fn from(cell: Ref<T>) -> Value {
        let value = Value::from_cell(cell.cell.cast());
        std::mem::forget(cell);
        value
    }
}

/// The state of a heap. It outlives the `Heap` while cells that hold nothing are still
/// referenced, since they are counted here until they are freed.
struct Inner {
    /// Every cell that holds references and has its payload: what the cycle pass walks.
    list: RefCell<Vec<NonNull<Header>>>,
    /// Cells whose count reached zero, not freed yet: the outermost free empties it.
    dead: RefCell<Vec<NonNull<Header>>>,
    /// Whether a free is emptying `dead`.
    freeing: Cell<bool>,
    /// The accounted size of every cell that has its payload.
    accounted: Cell<u64>,
    /// The accounted size past which an allocation runs the cycle pass first.
    threshold: Cell<u64>,
    /// How many cycle passes have run.
    passes: Cell<u64>,
    /// How many cells, and references from them, the cycle passes walked that no fuel has
    /// paid for yet.
    walked: Cell<u64>,
    /// The accounted size the cells may reach.
    cap: Cell<u64>,
    /// Whether an allocation took the accounted size past the cap, also after a pass.
    over: Cell<bool>,
    /// How many cells have their payload.
    cells: Cell<usize>,
    /// Whether the `Heap` exists.
    open: Cell<bool>,
    /// How many [`Weak`]s refer to each cell that has any.
    weaks: RefCell<HashMap<NonNull<Header>, u32>>,
    /// How many [`Weak`]s exist: the state stays while one does.
    weak_total: Cell<usize>,
    /// The ids of the cells with [`Weak`]s that lost their payload, in the order they did.
    died: RefCell<Vec<usize>>,
}

impl Inner {
    /// Counts one more [`Weak`] of `cell`.
    fn weaken(&self, cell: NonNull<Header>) {
        *self.weaks.borrow_mut().entry(cell).or_insert(0) += 1;
        self.weak_total.set(self.weak_total.get() + 1);
    }

    /// Marks the heap over its cap when `size` more bytes would take the accounted size past
    /// it, also after a cycle pass.
    fn check_cap(&self, size: u64) {
        if !self.over.get() && self.accounted.get().saturating_add(size) > self.cap.get() {
            self.collect();
            if self.accounted.get().saturating_add(size) > self.cap.get() {
                self.over.set(true);
            }
        }
    }

    /// The cycle pass: frees every cell that holds references and is reached from no
    /// reference outside the cells that hold references.
    fn collect(&self) {
        self.passes.set(self.passes.get() + 1);
        let cells = self.hold();
        self.walked.set(self.walked.get() + cells.len() as u64);
        let reached = self.reached(&cells);
        self.settle(cells, |index| reached[index] != 0);
    }

    /// Every cell that holds references, each with one more count: until `settle` gives it
    /// back, none of them is freed and the list does not change, whatever a `trace` or a
    /// `Drop` does meanwhile.
    fn hold(&self) -> Vec<NonNull<Header>> {
        let cells = self.list.borrow().clone();
        for cell in &cells {
            // SAFETY: the list holds allocated cells.
            unsafe { cell.as_ref() }.retain();
        }
        cells
    }

    /// For each of `cells`, which `hold` returned, a number that is zero when nothing but
    /// cells of a cycle no one else reaches refers to the cell.
    ///
    /// QuickJS subtracts and restores in the cells' own counts. Here the subtraction is done
    /// in a copy, so that the counts stay right whatever a `trace` reports.
    fn reached(&self, cells: &[NonNull<Header>]) -> Vec<u32> {
        // The position among `cells` of a child that is one of them.
        let position = |child: NonNull<Header>| {
            // SAFETY: `trace` is given references that own a count, so `child` is allocated.
            let header = unsafe { child.as_ref() };
            let index = header.index.get() as usize;
            (ptr::eq(header.heap.get(), self) && cells.get(index) == Some(&child)).then_some(index)
        };
        let trace = |cell: NonNull<Header>, visit: &mut dyn FnMut(NonNull<Header>, Edge)| {
            // SAFETY: a held cell of the list: allocated, with its payload, of the type its
            // vtable was made for. Nothing borrows a payload mutably during a pass, which
            // starts from `&mut Heap`.
            unsafe { (cell.as_ref().vtable.trace)(cell, &mut Tracer { visit }) }
        };

        // The references to each cell, without the one `hold` took.
        // SAFETY: held cells are allocated.
        let counts = cells
            .iter()
            .map(|cell| unsafe { cell.as_ref() }.count.get() - 1);
        let mut counts: Vec<u32> = counts.collect();
        // Every reference traced is walked work, as every cell is.
        let mut edges: u64 = 0;
        // Take away the references the cells hold to each other (QuickJS's `gc_decref`),
        // the weak ones too. What is left above zero is referred to from outside them.
        for &cell in cells {
            trace(cell, &mut |child, _| {
                edges += 1;
                if let Some(index) = position(child) {
                    counts[index] = counts[index].saturating_sub(1);
                }
            });
        }
        // Whatever those reach is reached too (`gc_scan`), but not through a weak reference,
        // and through an entry of a weak map only once its key is reached: the values that
        // wait for their key are reached with it, so chains of entries resolve.
        let above_zero = |index: &usize| counts[*index] != 0;
        let mut reached: Vec<usize> = (0..cells.len()).filter(above_zero).collect();
        let mut waiting: HashMap<usize, Vec<NonNull<Header>>> = HashMap::new();
        while let Some(index) = reached.pop() {
            let mut mark = |child: NonNull<Header>, counts: &mut Vec<u32>| {
                if let Some(index) = position(child)
                    && counts[index] == 0
                {
                    counts[index] = 1;
                    reached.push(index);
                }
            };
            for value in waiting.remove(&index).unwrap_or_default() {
                mark(value, &mut counts);
            }
            trace(cells[index], &mut |child, edge| {
                edges += 1;
                match edge {
                    Edge::Strong => mark(child, &mut counts),
                    Edge::Weak => {}
                    Edge::Ephemeron(key) => {
                        // SAFETY: a `Weak` keeps the key's cell allocated.
                        let dead = unsafe { key.as_ref() }.heap.get().is_null();
                        match (dead, position(key)) {
                            (true, _) => {}
                            (false, Some(key)) if counts[key] == 0 => {
                                waiting.entry(key).or_default().push(child);
                            }
                            // A key that is reached, or that the pass does not walk (a symbol).
                            (false, _) => mark(child, &mut counts),
                        }
                    }
                }
            });
        }
        self.walked.set(self.walked.get() + edges);
        counts
    }

    /// Gives back the count `hold` took on each of `cells`, dropping first the payload of
    /// those `keep` refuses, in the list's order (QuickJS's `gc_free_cycles`). A cell whose
    /// payload is dropped is freed when its last reference is given back: by this, or by
    /// the drop of the other payloads of its cycle.
    fn settle(&self, cells: Vec<NonNull<Header>>, keep: impl Fn(usize) -> bool) {
        for (index, cell) in cells.into_iter().enumerate() {
            if keep(index) {
                // SAFETY: allocated, and the count is the one `hold` took.
                unsafe { release(cell) };
            } else {
                // SAFETY: a held cell of the list, so allocated, counted here and with its
                // payload; the count is the one `hold` took; the pass starts from
                // `&mut Heap`, so nothing borrows the payload.
                unsafe { kill(self, cell) };
            }
        }
    }

    /// Frees the state once the `Heap` is dropped and no cell is counted in it.
    ///
    /// # Safety
    /// `inner` is allocated, and nothing uses it after the call unless the heap is open, a
    /// cell is counted or a free is in progress.
    unsafe fn close(inner: NonNull<Inner>) {
        // SAFETY: allocated, as the caller says.
        let state = unsafe { inner.as_ref() };
        let unused = state.cells.get() == 0 && state.weak_total.get() == 0;
        if !state.open.get() && unused && !state.freeing.get() {
            // SAFETY: allocated by `Heap::new` as a `Box`, and neither the heap, a cell nor a
            // free in progress refers to it any more.
            drop(unsafe { Box::from_raw(inner.as_ptr()) });
        }
    }
}

/// What a heap does with a cell it does not hold.
#[cold]
#[inline(never)]
fn not_owned() -> ! {
    panic!("the cell was freed by a cycle pass or belongs to another heap")
}

/// Gives back one count of a cell, and frees the cell when it was the last.
///
/// # Safety
/// `header` is the header of an allocated cell, and the caller owns one of its counts, which
/// it does not use again.
#[inline(always)]
unsafe fn release(header: NonNull<Header>) {
    {
        // SAFETY: allocated, as the caller says.
        let header = unsafe { header.as_ref() };
        let count = header.count.get();
        if count == SHARED {
            return;
        }
        header.count.set(count - 1);
        if count != 1 {
            return;
        }
    }
    // SAFETY: as the caller says, with the count now given back and zero.
    unsafe { free(header) }
}

/// Frees the cell of `header`, whose count is zero.
///
/// # Safety
/// `header` is the header of an allocated cell whose last count was just given back.
#[cold]
#[inline(never)]
unsafe fn free(header: NonNull<Header>) {
    let (inner, vtable) = {
        // SAFETY: allocated, as the caller says.
        let header = unsafe { header.as_ref() };
        (header.heap.get(), header.vtable)
    };
    let Some(inner) = NonNull::new(inner.cast_mut()) else {
        // The payload is dropped already and this was the last reference to what is left.
        // SAFETY: the cell was allocated with this layout by `Heap::alloc`, and its count is
        // zero, so nothing refers to it.
        unsafe { dealloc(header.as_ptr().cast(), vtable.layout) };
        return;
    };
    // SAFETY: a cell with its payload is counted in its heap's state, which is therefore
    // allocated; `Inner::close` below is the only place that frees it.
    let state = unsafe { inner.as_ref() };
    // The free's own count, which `kill` gives back.
    // SAFETY: allocated, as the caller says.
    unsafe { header.as_ref() }.count.set(1);
    // A cell's children are freed by the loop below, not by recursion: a chain of any length
    // frees in constant stack. Last in, first out, as QuickJS frees them. Only the outermost
    // free runs the loop and may close the state: one nested in it would close a state the
    // outer one still uses.
    if vtable.leaf {
        // What a cell that holds nothing refers to (a symbol's description) is freed inside
        // its own free, which nests no deeper than such cells refer to each other.
        let nested = state.freeing.replace(true);
        // SAFETY: an allocated cell of this heap with its payload, and the count just set.
        unsafe { kill(state, header) };
        if nested {
            return;
        }
    } else {
        state.dead.borrow_mut().push(header);
        if state.freeing.replace(true) {
            return;
        }
    }
    loop {
        let next = state.dead.borrow_mut().pop();
        let Some(next) = next else { break };
        // SAFETY: `dead` holds allocated cells of this heap with their payload, each with
        // the one count set above, and each is taken from it once.
        unsafe { kill(state, next) };
    }
    state.freeing.set(false);
    // SAFETY: allocated; `state` is not used after this.
    unsafe { Inner::close(inner) };
}

/// Drops a cell's payload and gives back the caller's count, which frees the cell's memory
/// unless something still refers to it.
///
/// # Safety
/// `header` is the header of an allocated cell, the caller owns one of its counts, and
/// nothing borrows its payload. If the payload has not been dropped, the cell is counted in
/// `state`.
unsafe fn kill(state: &Inner, header: NonNull<Header>) {
    // SAFETY: allocated, as the caller says.
    let (heap, drop_payload) = {
        let header = unsafe { header.as_ref() };
        (header.heap.get(), header.vtable.drop_payload)
    };
    // A null heap: a payload's `Drop` dropped the heap while this cell waited its turn to be
    // freed, and the heap dropped this payload with every other.
    if !heap.is_null() {
        // SAFETY: allocated, and counted in `state` since its payload is not dropped.
        unlink(state, unsafe { header.as_ref() });
        // SAFETY: the payload is initialised, since the heap was still set, and unborrowed,
        // as the caller says; the cell's type is the one its vtable was made for.
        unsafe { drop_payload(header) };
    }
    // SAFETY: the caller's count, given back once. With the heap cleared this frees the
    // cell's memory, or leaves it to the last reference a wrong `Trace` or `Drop` kept.
    unsafe { release(header) };
}

/// Takes a cell that is about to lose its payload out of its heap's list and accounts.
fn unlink(state: &Inner, header: &Header) {
    if !header.vtable.leaf {
        let mut list = state.list.borrow_mut();
        let index = header.index.get();
        list.swap_remove(index as usize);
        if let Some(moved) = list.get(index as usize) {
            // SAFETY: the list holds allocated cells.
            unsafe { moved.as_ref() }.index.set(index);
        }
    }
    state
        .accounted
        .set(state.accounted.get() - header.size.get());
    state.cells.set(state.cells.get() - 1);
    // From here the cell is not this heap's: no one reaches its payload again.
    header.heap.set(ptr::null());
    let cell = NonNull::from(header);
    if state.weaks.borrow().contains_key(&cell) {
        // Its `Weak`s keep its memory, through a count the last of them gives back.
        header.retain();
        state.died.borrow_mut().push(cell.as_ptr().addr());
    }
}

/// A heap: the cells of one runtime, their accounted size and their cycle pass.
pub struct Heap {
    inner: NonNull<Inner>,
}

impl Heap {
    /// An empty heap.
    pub fn new() -> Heap {
        let inner = Box::new(Inner {
            list: RefCell::default(),
            dead: RefCell::default(),
            freeing: Cell::new(false),
            accounted: Cell::new(0),
            threshold: Cell::new(FIRST_THRESHOLD),
            walked: Cell::new(0),
            passes: Cell::new(0),
            cap: Cell::new(u64::MAX),
            over: Cell::new(false),
            cells: Cell::new(0),
            open: Cell::new(true),
            weaks: RefCell::default(),
            weak_total: Cell::new(0),
            died: RefCell::default(),
        });
        Heap {
            inner: Box::into_non_null(inner),
        }
    }

    fn state(&self) -> &Inner {
        // SAFETY: allocated by `new` and freed by `Inner::close`, never while the heap exists.
        unsafe { self.inner.as_ref() }
    }

    /// Allocates a cell for `payload` and returns the only reference to it.
    ///
    /// When the cell can hold references and would take the accounted size past the
    /// threshold, the cycle pass runs first. The threshold starts at 256 KiB, and after such
    /// a pass is 1.5 times the size still accounted, or 256 KiB if that is more.
    pub fn alloc<T: Trace>(&mut self, payload: T) -> Ref<T> {
        #[cfg(target_pointer_width = "64")]
        const {
            assert!(
                size_of::<CellBox<T>>() as u64 == T::SIZE,
                "Accounted::SIZE is the cell's size in the 64-bit layout, its header included"
            )
        };
        let state = self.state();
        let size = T::SIZE + payload.extra();
        let leaf = VTableOf::<T>::VTABLE.leaf;
        // Only a cell that holds references can close a cycle, so only its allocation runs
        // the pass, as in QuickJS only an object's does. The next pass waits until half as
        // much again as what this one left alive is accounted.
        if !leaf && state.accounted.get() + size > state.threshold.get() {
            state.collect();
            let live = state.accounted.get();
            state.threshold.set((live + live / 2).max(FIRST_THRESHOLD));
        }
        state.check_cap(size);
        let cell = Box::new(CellBox {
            header: Header {
                count: Cell::new(1),
                index: Cell::new(0),
                vtable: VTableOf::<T>::VTABLE,
                heap: Cell::new(self.inner.as_ptr()),
                size: Cell::new(size),
            },
            payload,
        });
        assert!(
            (&raw const *cell).addr() as u64 <= layout::PAYLOAD,
            "a cell's address fits a value's payload"
        );
        let cell = Box::into_non_null(cell);
        if !leaf {
            let mut list = state.list.borrow_mut();
            let index = u32::try_from(list.len()).expect("fewer than 2^32 cells");
            // SAFETY: allocated just above, and not yet shared.
            unsafe { cell.as_ref() }.header.index.set(index);
            list.push(cell.cast());
        }
        state.accounted.set(state.accounted.get() + size);
        state.cells.set(state.cells.get() + 1);
        Ref {
            cell,
            _owns: PhantomData,
        }
    }

    /// Panics unless `header` is a cell of this heap that has its payload.
    #[inline(always)]
    fn owns(&self, header: &Header) {
        if !ptr::eq(header.heap.get(), self.inner.as_ptr()) {
            not_owned();
        }
    }

    /// The payload of `cell`.
    pub fn get<'a, T: Trace<Holds = References>>(&'a self, cell: &'a Ref<T>) -> &'a T {
        self.owns(cell.header());
        // SAFETY: `cell` owns a count for `'a`, so the cell is allocated; it is this heap's,
        // so its payload is not dropped; and a `&mut` to a payload borrows this heap
        // mutably, which the shared borrow for `'a` excludes.
        unsafe { &(*cell.cell.as_ptr()).payload }
    }

    /// The payload of `cell`, to change. Call [`Heap::reaccount`] after a change of what
    /// [`Accounted::extra`] gives.
    pub fn get_mut<'a, T: Trace<Holds = References>>(&'a mut self, cell: &'a Ref<T>) -> &'a mut T {
        self.owns(cell.header());
        // SAFETY: as in `get`; and every other borrow of a payload that holds references
        // borrows this heap, which is borrowed mutably for `'a`, so this is the only one.
        // What drops a payload either needs the heap (a cycle pass) or a count of zero.
        unsafe { &mut (*cell.cell.as_ptr()).payload }
    }

    /// The payload of the cell `value` refers to, when that payload is a `T`.
    pub fn payload<'a, T: Trace<Holds = References>>(&'a self, value: &'a Value) -> Option<&'a T> {
        let cell = value.cell_of::<T>()?;
        // SAFETY: `value` owns a count for `'a`, so the cell is allocated.
        self.owns(unsafe { &(*cell.as_ptr()).header });
        // SAFETY: as in `get`, with the count `value` owns in place of a `Ref`'s.
        Some(unsafe { &(*cell.as_ptr()).payload })
    }

    /// The payload of the cell `value` refers to, to change, when that payload is a `T`. Call
    /// [`Heap::reaccount`] after a change of what [`Accounted::extra`] gives.
    pub fn payload_mut<'a, T: Trace<Holds = References>>(
        &'a mut self,
        value: &'a Value,
    ) -> Option<&'a mut T> {
        let cell = value.cell_of::<T>()?;
        // SAFETY: `value` owns a count for `'a`, so the cell is allocated.
        self.owns(unsafe { &(*cell.as_ptr()).header });
        // SAFETY: as in `get_mut`, with the count `value` owns in place of a `Ref`'s.
        Some(unsafe { &mut (*cell.as_ptr()).payload })
    }

    /// Counts `cell` at its current size, after its payload grew or shrank.
    pub fn reaccount<T: Trace<Holds = References>>(&mut self, cell: &Ref<T>) {
        let size = T::SIZE + self.get(cell).extra();
        let (state, header) = (self.state(), cell.header());
        if size > header.size.get() {
            state.check_cap(size - header.size.get());
        }
        state
            .accounted
            .set(state.accounted.get() - header.size.get() + size);
        header.size.set(size);
    }

    /// Bounds the accounted size: an allocation that would take it past `cap` runs a cycle
    /// pass, and when that is not enough the heap is over its cap. No bound when `None`.
    pub fn set_cap(&mut self, cap: Option<u64>) {
        self.state().cap.set(cap.unwrap_or(u64::MAX));
    }

    /// How many more bytes fit under the cap as the heap is.
    pub fn room_under_cap(&self) -> u64 {
        let state = self.state();
        state.cap.get().saturating_sub(state.accounted.get())
    }

    /// Whether `size` more bytes fit under the cap as the heap is.
    pub fn within_cap(&self, size: u64) -> bool {
        let state = self.state();
        state.accounted.get().saturating_add(size) <= state.cap.get()
    }

    /// Whether the cycle passes owe a unit of fuel or more, or the heap is over its cap.
    pub fn owes(&self) -> bool {
        let state = self.state();
        state.walked.get() >= CELLS_PER_UNIT || state.over.get()
    }

    /// The units of fuel the cycle passes owe for the cells they walked, one for each
    /// [`CELLS_PER_UNIT`](crate::limits::CELLS_PER_UNIT); the cells short of a unit stay owed.
    pub fn take_walked(&self) -> u64 {
        let state = self.state();
        let walked = state.walked.get();
        state.walked.set(walked % CELLS_PER_UNIT);
        walked / CELLS_PER_UNIT
    }

    /// Whether an allocation took the accounted size past the cap, also after a cycle pass,
    /// since the last [`Heap::clear_over_cap`].
    pub fn over_cap(&self) -> bool {
        self.state().over.get()
    }

    /// Forgets that the cap was passed.
    pub fn clear_over_cap(&mut self) {
        self.state().over.set(false);
    }

    /// A reference to the cell `value` refers to that does not keep its payload; `None` for
    /// a value that is no cell.
    pub fn downgrade(&self, value: &Value) -> Option<Weak> {
        let cell = value.header()?;
        self.state().weaken(cell);
        Some(Weak {
            cell,
            inner: self.inner,
        })
    }

    /// The [`Weak::id`] a weak reference to the cell `value` refers to has; `None` for a
    /// value that is no cell.
    pub fn id(value: &Value) -> Option<usize> {
        value.header().map(|cell| cell.as_ptr().addr())
    }

    /// Whether a cell with [`Weak`]s lost its payload since the last [`Heap::take_died`].
    pub fn has_died(&self) -> bool {
        !self.state().died.borrow().is_empty()
    }

    /// The [`Weak::id`]s of the cells with [`Weak`]s that lost their payload since the last
    /// call, in the order they did. A holder that finds an id here among its weak references
    /// checks [`Weak::is_alive`]: the id may name a newer cell once every `Weak` of the dead
    /// one is gone.
    pub fn take_died(&self) -> Vec<usize> {
        std::mem::take(&mut *self.state().died.borrow_mut())
    }

    /// Runs the cycle pass: frees the cells that only cycles keep alive.
    pub fn collect(&mut self) {
        self.state().collect();
    }

    /// How many cycle passes have run, asked for or not.
    pub fn passes(&self) -> u64 {
        self.state().passes.get()
    }

    /// The accounted size of every cell alive in this heap.
    pub fn accounted(&self) -> u64 {
        self.state().accounted.get()
    }
}

impl Heap {
    /// What copies cells of other heaps into this one.
    pub fn copier(&mut self) -> Copier<'_> {
        Copier {
            to: self.inner,
            copies: HashMap::default(),
            work: Vec::new(),
            share: false,
            _heap: PhantomData,
        }
    }

    /// What copies cells of other heaps into this one, except the cells of a type that
    /// shares, which it makes shared: never changed, counted or freed again, and from then
    /// on what every copy refers to in place of a copy of its own. Shared cells stay
    /// allocated until the process ends, with the state of the heap they were made in.
    /// Used on a template before any other thread has it: what other threads do with a
    /// template is read it.
    pub(crate) fn sharing_copier(&mut self) -> Copier<'_> {
        let mut copier = self.copier();
        copier.share = true;
        copier
    }

    /// The name of the type of the cell `value` refers to, when it refers to one.
    pub fn type_name(value: &Value) -> Option<&'static str> {
        // SAFETY: the value owns a count, so its cell is allocated.
        value
            .header()
            .map(|header| (unsafe { header.as_ref() }.vtable.name)())
    }

    /// Whether the cell `value` refers to can be copied into another heap; true for a value
    /// that refers to none.
    pub fn copies(value: &Value) -> bool {
        // SAFETY: the value owns a count, so its cell is allocated.
        value
            .header()
            .is_none_or(|header| unsafe { header.as_ref() }.vtable.copies)
    }

    /// The values the payload of the cell `value` refers to holds, as its `trace` reports
    /// them; none for a cell that holds no references or has lost its payload.
    pub fn children(value: &Value) -> Vec<Value> {
        let Some(header) = value.header() else {
            return Vec::new();
        };
        // SAFETY: the value owns a count, so its cell is allocated.
        let cell = unsafe { header.as_ref() };
        if cell.heap.get().is_null() {
            return Vec::new();
        }
        let mut children = Vec::new();
        let mut visit = |child: NonNull<Header>, _| {
            // SAFETY: a traced reference owns a count, so `child` is allocated; the clone
            // takes the count the new value owns.
            unsafe { child.as_ref() }.retain();
            children.push(Value::from_cell(child));
        };
        // SAFETY: a cell with its payload, of the type its vtable was made for, borrowed
        // shared only.
        unsafe { (cell.vtable.trace)(header, &mut Tracer { visit: &mut visit }) };
        children
    }
}

/// The hasher of the copier's table: a cell's address.
#[derive(Default)]
struct AddressHasher(u64);

impl std::hash::Hasher for AddressHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 << 8 | u64::from(*byte)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_usize(&mut self, address: usize) {
        self.0 = (address as u64 >> 3).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// Copies cells of other heaps into one heap: each cell once, however often it is reached,
/// its references to cells of its heap made references to their copies, so the copies have
/// the same graph, cycles included. The cells copied are only read, so a heap that nothing
/// changes may be copied from on several threads at once.
pub struct Copier<'a> {
    to: NonNull<Inner>,
    copies: HashMap<NonNull<Header>, NonNull<Header>, std::hash::BuildHasherDefault<AddressHasher>>,
    /// The copies whose payload is not written yet, with the cells they copy.
    work: Vec<(NonNull<Header>, NonNull<Header>)>,
    /// Whether the cells of a type that shares are made shared instead of copied.
    share: bool,
    _heap: PhantomData<&'a mut Heap>,
}

impl Copier<'_> {
    /// The copy of `value`: a value that refers to no cell is itself.
    pub fn value(&mut self, value: &Value) -> Value {
        match value.header() {
            Some(header) => Value::from_cell(self.copy(header)),
            None => value.clone(),
        }
    }

    /// The copy of `cell`.
    pub fn cell<T: Trace>(&mut self, cell: &Ref<T>) -> Ref<T> {
        let copy = self.copy(cell.cell.cast());
        Ref {
            cell: copy.cast(),
            _owns: PhantomData,
        }
    }

    /// A count of the copy of `from`, made first when there is none; `from` itself when it
    /// is shared.
    fn copy(&mut self, from: NonNull<Header>) -> NonNull<Header> {
        // SAFETY: a reference to `from` is held by what is copied, so it is allocated.
        let header = unsafe { from.as_ref() };
        if header.count.get() == SHARED {
            return from;
        }
        if self.share && header.vtable.shares && !header.heap.get().is_null() {
            // SAFETY: a cell with its payload; `sharing_copier`'s caller promises that no
            // other thread reads it now.
            unsafe { (header.vtable.share)(from) };
            header.count.set(SHARED);
            return from;
        }
        let to = match self.copies.get(&from) {
            Some(to) => *to,
            None => {
                // SAFETY: a reference to `from` is held by what is copied, so it is allocated.
                let header = unsafe { from.as_ref() };
                assert!(
                    !header.heap.get().is_null() && header.vtable.copies,
                    "a cell that is copied has its payload and a type that copies"
                );
                let vtable = header.vtable;
                // SAFETY: a cell's layout has a non-zero size: its header.
                let cell = unsafe { std::alloc::alloc(vtable.layout) };
                let Some(cell) = NonNull::new(cell.cast::<Header>()) else {
                    std::alloc::handle_alloc_error(vtable.layout);
                };
                assert!(
                    cell.as_ptr().addr() as u64 <= layout::PAYLOAD,
                    "a cell's address fits a value's payload"
                );
                // SAFETY: the target heap's state is allocated while its heap exists, which
                // the copier's borrow of it keeps.
                let state = unsafe { self.to.as_ref() };
                let size = header.size.get();
                // SAFETY: allocated just above with the layout of a cell of this type,
                // whose header comes first; the payload is written by `finish`.
                unsafe {
                    cell.write(Header {
                        count: Cell::new(0),
                        index: Cell::new(0),
                        vtable,
                        heap: Cell::new(self.to.as_ptr()),
                        size: Cell::new(size),
                    })
                };
                if !vtable.leaf {
                    let mut list = state.list.borrow_mut();
                    let index = u32::try_from(list.len()).expect("fewer than 2^32 cells");
                    // SAFETY: written just above.
                    unsafe { cell.as_ref() }.index.set(index);
                    list.push(cell);
                }
                state.accounted.set(state.accounted.get() + size);
                state.cells.set(state.cells.get() + 1);
                self.copies.insert(from, cell);
                self.work.push((from, cell));
                cell
            }
        };
        // SAFETY: allocated above, and freed only once its counts are given back.
        unsafe { to.as_ref() }.retain();
        to
    }

    /// Writes the payload of every copy, copying what each refers to in turn. Until it
    /// returns, the copies' payloads are not to be read.
    pub fn finish(mut self) {
        /// Aborts when a copy panics: the target heap then has cells without a payload.
        struct Abort;
        impl Drop for Abort {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    std::process::abort();
                }
            }
        }
        let abort = Abort;
        while let Some((from, to)) = self.work.pop() {
            // SAFETY: `from` is allocated and has its payload (checked when its copy was
            // made), and `to` is its copy, a cell of the same type not written yet.
            unsafe { (from.as_ref().vtable.copy)(from, to, &mut self) };
        }
        drop(abort);
        // SAFETY: as in `copy`.
        let state = unsafe { self.to.as_ref() };
        let live = state.accounted.get();
        state
            .threshold
            .set(state.threshold.get().max(live + live / 2));
    }
}

impl Default for Heap {
    fn default() -> Heap {
        Heap::new()
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        let state = self.state();
        // Without the heap no payload that holds references can be reached again, so each
        // is dropped now: what still refers to such a cell keeps only its memory, and no
        // cycle among them is left behind.
        state.settle(state.hold(), |_| false);
        state.open.set(false);
        // SAFETY: allocated; the heap does not use its state again.
        unsafe { Inner::close(self.inner) };
    }
}

/// A runtime on its way to another thread. A runtime is not `Send` by itself: its values
/// count their cells without atomics, so one kept outside it while it runs on another
/// thread would race with it.
pub struct Sendable(crate::Runtime);

// SAFETY: `Sendable::new`'s caller promises that nothing outside the runtime refers to its
// cells or shares what it holds, so everything that touches its heap moves with it.
unsafe impl Send for Sendable {}

impl Sendable {
    /// `runtime`, to move to another thread.
    ///
    /// # Safety
    /// Until [`Sendable::into_inner`] gives it back on the thread it moved to, nothing
    /// outside `runtime` refers to its cells (no `Value`, `Ref` or string of it is kept
    /// elsewhere) or shares state with what it holds (the hooks it was given).
    pub unsafe fn new(runtime: crate::Runtime) -> Sendable {
        Sendable(runtime)
    }

    /// The runtime, on the thread it moved to.
    pub fn into_inner(self) -> crate::Runtime {
        self.0
    }
}

// SAFETY: a template's runtime is built on one thread and never run, changed or counted
// after: copies read its cells through shared references only (`Copier`, whose `copy`s
// change nothing), and nothing outside the template refers to its cells, so it is dropped
// once, by the last owner of the template, with everything of it.
unsafe impl Send for crate::embed::Template {}
// SAFETY: as above: what other threads do with a template is read it.
unsafe impl Sync for crate::embed::Template {}
