//! The arena a parse's tree lives in, and the budget that lends it room and fuel.
//!
//! The arena takes room from the budget before its allocator may grow, in steps of 4 KiB
//! doubling to 1 MiB and then 1 MiB at a time (more when one allocation needs more), and
//! caps the allocator at the room it holds: the allocator's chunks, at their real capacity,
//! never pass that room, so what a parse holds is at most the room it took.

use std::alloc::Layout;
use std::cell::Cell;

/// A value in the arena.
pub type Box<'a, T> = bumpalo::boxed::Box<'a, T>;
/// A list in the arena.
pub type Vec<'a, T> = bumpalo::collections::Vec<'a, T>;

/// What an embedder lends a parse: room for its memory and fuel for its work.
pub trait Budget {
    /// Takes room for `bytes` more of the parse's memory; an error ends the parse.
    fn take(&mut self, bytes: usize) -> Result<(), Exhausted>;
    /// Charges `units` of work; an error ends the parse.
    fn charge(&mut self, units: u64) -> Result<(), Exhausted>;
}

/// Why a budget ended a parse.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Exhausted {
    /// No room was left.
    Memory,
    /// No fuel was left.
    Fuel,
    /// The embedder stopped the work.
    Stopped,
}

/// A budget without limits, for the tools.
#[derive(Clone, Copy, Debug, Default)]
pub struct Unbounded;

impl Budget for Unbounded {
    fn take(&mut self, _: usize) -> Result<(), Exhausted> {
        Ok(())
    }

    fn charge(&mut self, _: u64) -> Result<(), Exhausted> {
        Ok(())
    }
}

/// The first step of room the arena takes.
const FIRST_STEP: usize = 4 << 10;
/// The largest step, once the steps have doubled to it.
const LARGEST_STEP: usize = 1 << 20;
/// What a chunk of the allocator needs beyond twice what it holds: its footer and the
/// rounding of its size, which can double a small chunk.
const CHUNK_SLACK: usize = 8 << 10;

/// The memory of one parse.
#[derive(Default)]
pub struct Arena {
    bump: bumpalo::Bump,
    /// The room taken from the budget so far, which caps the allocator.
    taken: Cell<usize>,
    /// The next step of room.
    step: Cell<usize>,
}

impl std::fmt::Debug for Arena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arena")
            .field("taken", &self.taken.get())
            .field("allocated", &self.bump.allocated_bytes())
            .finish()
    }
}

impl Arena {
    /// An arena that holds nothing yet.
    pub fn new() -> Arena {
        let bump = bumpalo::Bump::new();
        bump.set_allocation_limit(Some(0));
        Arena {
            bump,
            taken: Cell::new(0),
            step: Cell::new(FIRST_STEP),
        }
    }

    /// The room the arena has taken from its budgets.
    pub fn taken(&self) -> usize {
        self.taken.get()
    }

    /// The bytes the arena's chunks hold, at most [`Arena::taken`].
    pub fn allocated(&self) -> usize {
        self.bump.allocated_bytes()
    }

    /// Takes the room for an allocation of `size` bytes aligned to `align` unless the
    /// current chunk has it.
    #[inline]
    fn ensure(&self, budget: &mut dyn Budget, size: usize, align: usize) -> Result<(), Exhausted> {
        match self.bump.chunk_capacity() >= size + align {
            true => Ok(()),
            false => self.grow(budget, size + align),
        }
    }

    /// Takes room so that the allocator can make a chunk of at least `need` bytes.
    #[cold]
    fn grow(&self, budget: &mut dyn Budget, need: usize) -> Result<(), Exhausted> {
        // The allocator's next chunk holds `need` and is at most twice as large, rounded.
        let chunk = need.saturating_mul(2).saturating_add(CHUNK_SLACK);
        let left = self.taken.get() - self.bump.allocated_bytes();
        if left >= chunk {
            return Ok(());
        }
        let step = self.step.get();
        let bytes = step.max(chunk - left);
        budget.take(bytes)?;
        self.step.set((step * 2).min(LARGEST_STEP));
        self.taken.set(self.taken.get() + bytes);
        self.bump.set_allocation_limit(Some(self.taken.get()));
        Ok(())
    }

    /// `value` in the arena.
    #[inline]
    pub(super) fn alloc<'a, T>(
        &'a self,
        budget: &mut dyn Budget,
        value: T,
    ) -> Result<Box<'a, T>, Exhausted> {
        let layout = Layout::new::<T>();
        self.ensure(budget, layout.size(), layout.align())?;
        Ok(Box::new_in(value, &self.bump))
    }

    /// A copy of `text` in the arena.
    pub(super) fn alloc_str<'a>(
        &'a self,
        budget: &mut dyn Budget,
        text: &str,
    ) -> Result<&'a str, Exhausted> {
        self.ensure(budget, text.len(), 1)?;
        Ok(self.bump.alloc_str(text))
    }

    /// An empty list, which allocates nothing.
    #[inline]
    pub(super) fn vec<'a, T>(&'a self) -> Vec<'a, T> {
        Vec::new_in(&self.bump)
    }

    /// Appends `value` to `list`, taking room first when the list grows.
    #[inline]
    pub(super) fn push<T>(
        &self,
        budget: &mut dyn Budget,
        list: &mut Vec<'_, T>,
        value: T,
    ) -> Result<(), Exhausted> {
        if list.len() == list.capacity() {
            self.reserve(budget, list, 1)?;
        }
        list.push(value);
        Ok(())
    }

    /// Makes room in `list` for `additional` more.
    #[cold]
    pub(super) fn reserve<T>(
        &self,
        budget: &mut dyn Budget,
        list: &mut Vec<'_, T>,
        additional: usize,
    ) -> Result<(), Exhausted> {
        loop {
            if list.try_reserve(additional).is_ok() {
                return Ok(());
            }
            let wanted = (list.capacity() * 2).max(list.len() + additional).max(4);
            let need = wanted.saturating_mul(size_of::<T>().max(1));
            // Whatever the allocator's chunk sizes, each round takes more room, so the
            // loop ends when the list fits or the budget refuses.
            let left = self.taken.get() - self.bump.allocated_bytes();
            self.grow(budget, need.max(left + 1))?;
        }
    }
}
