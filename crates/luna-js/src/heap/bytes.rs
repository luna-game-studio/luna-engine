//! Bytes a buffer holds outside the cells of its heap: a block shared by runtimes on any
//! thread, and memory the host lends.

use std::alloc::{Layout, alloc_zeroed};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// The bytes of a `SharedArrayBuffer`, which runtimes on several threads read and write at
/// once. Every access is atomic, so a race between agents is never a data race in Rust's
/// sense: a plain read or write goes a byte at a time, as ECMA-262's memory model lets a
/// racing access tear, and an `Atomics` operation reads and writes its lane whole under the
/// lock of the lane's 8 bytes, with sequentially consistent byte accesses inside. Every
/// access is a byte's, never a wider atomic over the same bytes, so the sizes of racing
/// accesses never mix.
///
/// A growable block is allocated at its maximum, zeroed, and grows by its length alone, so
/// it never moves.
pub struct SharedBlock {
    bytes: Box<[AtomicU8]>,
    len: AtomicUsize,
}

/// How many locks the lanes of every shared block take turns on.
const STRIPES: usize = 64;

/// The locks of `Atomics` operations: a lane's 8-byte aligned block of its shared block
/// picks one.
static STRIPE_LOCKS: [Mutex<()>; STRIPES] = [const { Mutex::new(()) }; STRIPES];

impl SharedBlock {
    /// A block of `len` zero bytes that can grow to `max`; `None` when the memory cannot be
    /// had.
    pub fn new(len: usize, max: usize) -> Option<Arc<SharedBlock>> {
        let bytes = zeroed(max.max(len))?;
        Some(Arc::new(SharedBlock {
            bytes,
            len: AtomicUsize::new(len),
        }))
    }

    /// The bytes the block has now.
    pub fn len(&self) -> usize {
        self.len.load(Ordering::SeqCst)
    }

    /// Whether the block has no bytes now.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes the block can grow to, all of them allocated.
    pub fn capacity(&self) -> usize {
        self.bytes.len()
    }

    /// Grows the block to `len` bytes: `false`, changing nothing, when that is fewer than
    /// it has or more than its capacity.
    pub fn grow(&self, len: usize) -> bool {
        let mut now = self.len();
        while len >= now && len <= self.capacity() {
            match self
                .len
                .compare_exchange_weak(now, len, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return true,
                Err(changed) => now = changed,
            }
        }
        false
    }

    /// Copies the bytes from `at` into `out`, a byte at a time.
    pub fn read(&self, at: usize, out: &mut [u8]) {
        let bytes = &self.bytes[at..at + out.len()];
        for (byte, out) in bytes.iter().zip(out) {
            *out = byte.load(Ordering::Relaxed);
        }
    }

    /// Copies `data` to the bytes from `at`, a byte at a time.
    pub fn write(&self, at: usize, data: &[u8]) {
        let bytes = &self.bytes[at..at + data.len()];
        for (byte, data) in bytes.iter().zip(data) {
            byte.store(*data, Ordering::Relaxed);
        }
    }

    /// Runs `operation` on the lane of `size` bytes at `at`, which is aligned to its size,
    /// as one indivisible step of every agent's `Atomics` operations: it reads the lane, and
    /// what it leaves in its argument is written back.
    pub fn atomic<R>(&self, at: usize, size: usize, operation: impl FnOnce(&mut [u8]) -> R) -> R {
        let _lock = self.lock(at);
        let mut lane = [0; 8];
        let lane = &mut lane[..size];
        let bytes = &self.bytes[at..at + size];
        for (byte, out) in bytes.iter().zip(lane.iter_mut()) {
            *out = byte.load(Ordering::SeqCst);
        }
        let mut before = [0; 8];
        before[..size].copy_from_slice(lane);
        let result = operation(lane);
        // A lane read and left as it was is not written: a load writes nothing.
        if lane[..] != before[..size] {
            for (byte, data) in bytes.iter().zip(lane.iter()) {
                byte.store(*data, Ordering::SeqCst);
            }
        }
        result
    }

    /// The lock of the 8-byte block of this block that holds `at`.
    fn lock(&self, at: usize) -> MutexGuard<'static, ()> {
        let block = (self.bytes.as_ptr().addr() + at) / 8;
        // A panic while the lock was held left no lane half written: the lock guards nothing
        // but the order of the steps.
        STRIPE_LOCKS[block % STRIPES]
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Where the block's bytes are: with an index, what names a lane among every agent's.
    pub fn address(&self) -> usize {
        self.bytes.as_ptr().addr()
    }
}

/// `len` zero bytes, as atomics, or `None` when the memory cannot be had. The allocator gives
/// zeroed memory without writing it, so a large growable block takes pages as it grows.
fn zeroed(len: usize) -> Option<Box<[AtomicU8]>> {
    if len == 0 {
        return Some(Box::new([]));
    }
    let layout = Layout::array::<AtomicU8>(len).ok()?;
    // SAFETY: the layout's size is not zero.
    let start = unsafe { alloc_zeroed(layout) };
    let start = NonNull::new(start)?.cast::<AtomicU8>();
    // SAFETY: `len` zeroed bytes allocated with the layout of `[AtomicU8; len]`, which a
    // `Box<[AtomicU8]>` frees with that layout; an `AtomicU8` is a byte, and a zero byte is
    // a valid one.
    Some(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(start.as_ptr(), len)) })
}

/// Memory the host lends a buffer: read and written in place, never freed by the runtime.
pub struct External {
    start: NonNull<u8>,
    len: usize,
    read_only: bool,
}

impl External {
    /// The `len` bytes at `start`.
    ///
    /// # Safety
    ///
    /// Until the `External` is dropped, `start` must point to `len` initialized bytes that
    /// are valid for reads, and for writes too unless `read_only`, on whatever thread uses
    /// the `External`; and nothing else may read or write them while the runtime that holds
    /// it runs code.
    pub unsafe fn new(start: *mut u8, len: usize, read_only: bool) -> External {
        let start = match len {
            0 => NonNull::dangling(),
            _ => NonNull::new(start).expect("an external buffer's memory is not null"),
        };
        External {
            start,
            len,
            read_only,
        }
    }

    /// The bytes.
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: valid for reads, and not written elsewhere while the runtime runs, as
        // `new`'s caller promised; the borrow of `self` keeps the runtime's own writes out.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }

    /// The bytes to write, unless the host lent them read-only.
    pub fn bytes_mut(&mut self) -> Option<&mut [u8]> {
        if self.read_only {
            return None;
        }
        // SAFETY: valid for writes, and not read or written elsewhere while the runtime runs,
        // as `new`'s caller promised; the borrow of `self` is the only one.
        Some(unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) })
    }

    /// Whether the host lent the bytes read-only.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn racing_agents_lose_no_atomic_update_and_plain_accesses_stay_bytes() {
        let block = SharedBlock::new(16, 64).unwrap();
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let block = block.clone();
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        block.atomic(0, 4, |lane| {
                            let n = u32::from_le_bytes(lane.try_into().unwrap()) + 1;
                            lane.copy_from_slice(&n.to_le_bytes());
                        });
                        block.write(8, &[1, 2, 3]);
                        let mut out = [0; 3];
                        block.read(8, &mut out);
                        assert!(block.grow(32) || block.len() == 32);
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .for_each(|thread| thread.join().unwrap());
        assert_eq!(
            block.atomic(0, 4, |lane| lane.to_vec()),
            200u32.to_le_bytes()
        );
        let mut out = [9; 4];
        block.read(28, &mut out);
        assert_eq!((block.len(), out), (32, [0; 4]));
        assert!(!block.grow(16) && !block.grow(65));
    }

    #[test]
    fn an_external_buffer_reads_and_writes_the_host_s_memory() {
        let mut memory = vec![1u8, 2, 3];
        // SAFETY: `memory` outlives the external, and nothing else touches it meanwhile.
        let mut external = unsafe { External::new(memory.as_mut_ptr(), 3, false) };
        external.bytes_mut().unwrap()[1] = 7;
        assert_eq!(external.bytes(), [1, 7, 3]);
        // SAFETY: as above.
        let empty = unsafe { External::new(std::ptr::null_mut(), 0, true) };
        assert!(empty.bytes().is_empty());
        assert_eq!(memory, [1, 7, 3]);
    }
}
