//! Recording closures stored in one reused byte buffer instead of a box each.

use std::mem::{MaybeUninit, align_of, size_of};
use std::ptr;

use crate::{PassContext, Result};

/// The unit closures are laid out in; its alignment is the most a stored closure may need.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Chunk(MaybeUninit<[u8; 16]>);

struct Entry {
    /// First chunk of the closure.
    at: usize,
    call: unsafe fn(*mut u8, &mut PassContext) -> Result<()>,
    drop: unsafe fn(*mut u8),
    /// Not yet called or dropped.
    live: bool,
}

/// Type-erased `FnOnce(&mut PassContext)` closures. Closures are plain values, so moving the
/// buffer when it grows moves them; each is called or dropped exactly once.
#[derive(Default)]
pub(crate) struct Records {
    chunks: Vec<Chunk>,
    entries: Vec<Entry>,
}

// SAFETY: a `Records` handed between threads holds no live closure: `RenderGraph` and
// `CompiledGraph`, which store live ones, are neither `Send` nor `Sync`, and storage goes back
// into a `TransientPool` only after `clear`.
unsafe impl Send for Records {}
unsafe impl Sync for Records {}

unsafe fn call<F: FnOnce(&mut PassContext) -> Result<()>>(
    p: *mut u8,
    ctx: &mut PassContext,
) -> Result<()> {
    // SAFETY: `p` holds a live `F` written by `push`; the entry is marked dead before the call.
    let f = unsafe { ptr::read(p.cast::<F>()) };
    f(ctx)
}

unsafe fn drop<F>(p: *mut u8) {
    // SAFETY: `p` holds a live `F` written by `push`.
    unsafe { ptr::drop_in_place(p.cast::<F>()) }
}

impl Records {
    /// Stores `f`; returns its index for `run`.
    pub fn push<F: FnOnce(&mut PassContext) -> Result<()>>(&mut self, f: F) -> usize {
        const {
            assert!(
                align_of::<F>() <= align_of::<Chunk>(),
                "closure over-aligned"
            )
        };
        let at = self.chunks.len();
        let n = size_of::<F>().div_ceil(size_of::<Chunk>());
        self.chunks.resize(at + n, Chunk(MaybeUninit::uninit()));
        // SAFETY: chunks `at..at + n` are in bounds, 16-aligned and large enough for `F`.
        unsafe { ptr::write(self.chunks.as_mut_ptr().add(at).cast::<F>(), f) };
        self.entries.push(Entry {
            at,
            call: call::<F>,
            drop: drop::<F>,
            live: true,
        });
        self.entries.len() - 1
    }

    /// Calls closure `i` (once; later calls do nothing).
    pub fn run(&mut self, i: usize, ctx: &mut PassContext) -> Result<()> {
        let e = &mut self.entries[i];
        if !e.live {
            return Ok(());
        }
        e.live = false;
        // SAFETY: the entry was live, so its chunks hold the closure `call` expects.
        unsafe { (e.call)(self.chunks.as_mut_ptr().add(e.at).cast(), ctx) }
    }

    /// Drops the closures not called; keeps the buffers' capacity.
    pub fn clear(&mut self) {
        for e in self.entries.drain(..) {
            if e.live {
                // SAFETY: a live entry's chunks hold its closure, dropped once here.
                unsafe { (e.drop)(self.chunks.as_mut_ptr().add(e.at).cast()) }
            }
        }
        self.chunks.clear();
    }
}

impl Drop for Records {
    fn drop(&mut self) {
        self.clear();
    }
}
