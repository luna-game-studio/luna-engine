//! Mutable access to the elements of one slice from parallel tasks that each touch different
//! elements (the bodies of different islands, the constraints of different batches, ...).

use std::marker::PhantomData;
use std::ops::Range;

use crate::body::Body;

/// A slice that parallel tasks index into. Callers promise that an element written by one task
/// is not touched by any other task at the same time; reading the same element from many tasks
/// is fine.
pub(crate) struct DisjointSlice<'a, T> {
    ptr: *mut T,
    len: usize,
    _slice: PhantomData<&'a mut [T]>,
}

impl<T> Clone for DisjointSlice<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for DisjointSlice<'_, T> {}

// SAFETY: the access rules above keep writes exclusive. Elements are written from other threads
// (`T: Send`) and read from many threads at once (`T: Sync`).
unsafe impl<T: Send> Send for DisjointSlice<'_, T> {}
unsafe impl<T: Send + Sync> Sync for DisjointSlice<'_, T> {}

impl<'a, T> DisjointSlice<'a, T> {
    pub fn new(slice: &'a mut [T]) -> Self {
        Self {
            ptr: slice.as_mut_ptr(),
            len: slice.len(),
            _slice: PhantomData,
        }
    }

    /// # Safety
    /// No other task may write element `i` while the reference lives.
    pub unsafe fn get(&self, i: usize) -> &'a T {
        assert!(i < self.len);
        // SAFETY: in bounds; the caller rules out concurrent writes.
        unsafe { &*self.ptr.add(i) }
    }

    /// # Safety
    /// No other reference to element `i` may exist while this one lives.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get_mut(&self, i: usize) -> &'a mut T {
        assert!(i < self.len);
        // SAFETY: in bounds; the caller guarantees exclusive access.
        unsafe { &mut *self.ptr.add(i) }
    }

    /// # Safety
    /// No other reference into `range` may exist while this one lives.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn slice_mut(&self, range: Range<usize>) -> &'a mut [T] {
        assert!(range.start <= range.end && range.end <= self.len);
        // SAFETY: in bounds; the caller guarantees exclusive access.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.add(range.start), range.len()) }
    }
}

/// The body slots of a `BodyManager`, indexed by body index from parallel tasks.
#[derive(Clone, Copy)]
pub(crate) struct BodySlots<'a>(DisjointSlice<'a, Option<Body>>);

impl<'a> BodySlots<'a> {
    pub fn new(slots: &'a mut [Option<Body>]) -> Self {
        Self(DisjointSlice::new(slots))
    }

    /// # Safety
    /// As `DisjointSlice::get`.
    pub unsafe fn get(&self, index: u32) -> &'a Body {
        // SAFETY: forwarded to the caller.
        unsafe { self.0.get(index as usize) }
            .as_ref()
            .expect("body exists")
    }

    /// # Safety
    /// As `DisjointSlice::get_mut`.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get_mut(&self, index: u32) -> &'a mut Body {
        // SAFETY: forwarded to the caller.
        unsafe { self.0.get_mut(index as usize) }
            .as_mut()
            .expect("body exists")
    }
}
