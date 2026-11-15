//! `luna-jit`, the typed tier: the functions `luna-tsc` types completely, lowered at run time
//! from its typed IR, the IR the module library's Rust is emitted from. [`lower`] writes them
//! in a flat form, whose every JavaScript rule is a call of the Rust function the emitted
//! Rust calls; [`compile`] turns that into machine code through Cranelift. The result is a
//! [`Library`], which `luna.script` links by fingerprint and calls as it calls a module
//! library's `luna_module_run_chunk` and `luna_module_call`.

pub mod flat;
pub mod lower;
#[cfg(not(target_arch = "wasm32"))]
mod native;
pub mod rt;
pub mod wasm;

use std::time::Duration;

use luna_abi::{LunaHostV2, status};

use flat::Entry;
use rt::Cx;

/// A generated function as the host enters it: the call, its frame, its capture record, its
/// encoded arguments and where its encoded result goes.
pub type EntryFn = unsafe extern "C" fn(*mut Cx, *mut u8, *const u8, *const u8, *mut u8);

/// A typed function of a library.
#[derive(Clone)]
struct Slot {
    entry: Entry,
    /// How the host enters it; none for a helper that takes or returns a record.
    enter: Option<EntryFn>,
    /// The address generated code calls it at; 0 while its code is not there.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    func: usize,
    /// The code it is in, kept in memory while a library has the function.
    #[cfg(not(target_arch = "wasm32"))]
    _code: Option<std::sync::Arc<native::Code>>,
}

/// A module's typed functions as generated code in memory: the typed tier's module library.
pub struct Library {
    /// The first function's id; the others follow in the description's order.
    ids: u32,
    slots: Vec<Slot>,
    texts: Vec<String>,
    /// How long each typed function compiled for this library took (not the ones it keeps
    /// from an earlier one), and the bytes of their code.
    pub compile_times: Vec<Duration>,
    pub code_bytes: usize,
}

/// What a load of a module keeps of the library of its last load.
#[cfg(not(target_arch = "wasm32"))]
pub struct Reuse {
    pub library: std::sync::Arc<Library>,
    /// Per typed function of the new load, the function of `library` (by its place there)
    /// whose code it keeps: one with the same key and fingerprint, typed against the same
    /// declarations and lowered with the same [`lower::Names`].
    pub keep: Vec<Option<usize>>,
}

/// Lowers every function of `typed` (its description's ids start at `ids`) to machine code.
#[cfg(not(target_arch = "wasm32"))]
pub fn compile(typed: &luna_tsc::Typed, ids: u32) -> Result<Library, String> {
    let names = lower::Names::fresh(typed, ids);
    assemble(lower::lower(typed, flat::T::I64, names)?, ids, None)
}

/// Turns functions lowered with 64-bit pointers into machine code; their ids start at `ids`.
/// The functions `reuse` keeps are not compiled: the library runs their earlier code. This
/// is the part of [`compile`] that takes time, and it needs nothing but its arguments, so it
/// can run on another thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn assemble(
    lowered: flat::Lowered,
    ids: u32,
    reuse: Option<&Reuse>,
) -> Result<Library, String> {
    let mut library = Library::keeping(&lowered, ids, reuse);
    let kept: Vec<usize> = library.slots.iter().map(|s| s.func).collect();
    if kept.iter().all(|at| *at != 0) {
        return Ok(library);
    }
    let code = std::sync::Arc::new(native::compile(&lowered, &kept)?);
    library.code_bytes = code.bytes;
    for (k, slot) in library.slots.iter_mut().enumerate() {
        if slot.func != 0 {
            continue;
        }
        let wrapper = slot.entry.func;
        // SAFETY: an entry's function was generated with the entry signature.
        slot.enter = wrapper
            .map(|w| unsafe { std::mem::transmute::<*const u8, EntryFn>(code.functions[w]) });
        slot.func = code.functions[k] as usize;
        slot._code = Some(code.clone());
        // A function's time is its own and its entry wrapper's.
        let time = match wrapper {
            Some(w) if w != k => code.times[k] + code.times[w],
            _ => code.times[k],
        };
        library.compile_times.push(time);
    }
    Ok(library)
}

#[cfg(not(target_arch = "wasm32"))]
impl Library {
    /// The library of `lowered`'s functions with the code `reuse` keeps and no other: what
    /// runs of a load while the rest compiles.
    pub fn keeping(lowered: &flat::Lowered, ids: u32, reuse: Option<&Reuse>) -> Library {
        let slot = |(k, e): (usize, &Entry)| {
            let keep = reuse.and_then(|r| Some((r, (*r.keep.get(k)?)?)));
            let kept = keep.and_then(|(r, j)| r.library.slots.get(j));
            kept.filter(|s| s.func != 0).cloned().unwrap_or(Slot {
                entry: e.clone(),
                enter: None,
                func: 0,
                _code: None,
            })
        };
        Library {
            ids,
            slots: lowered.entries.iter().enumerate().map(slot).collect(),
            texts: lowered.texts.clone(),
            compile_times: Vec::new(),
            code_bytes: 0,
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Library {
    /// The library of a module's typed functions (`entries`, numbered from `ids` up, with the
    /// texts their code names) whose WebAssembly module ([`wasm::module`]) was instantiated
    /// with `base` as its place in this module's function table.
    ///
    /// # Safety
    /// The table holds the module's function `k` at `base + k`.
    pub unsafe fn installed(entries: Vec<Entry>, texts: Vec<String>, ids: u32, base: u32) -> Self {
        let slot = |(k, entry): (usize, Entry)| {
            // SAFETY: a function pointer is a table index here, and the caller's: the slot
            // holds the entry's function, which was generated with the entry signature.
            let enter = entry
                .func
                .map(|w| unsafe { std::mem::transmute::<usize, EntryFn>(base as usize + w) });
            Slot {
                entry,
                enter,
                func: base as usize + k,
            }
        };
        Library {
            ids,
            slots: entries.into_iter().enumerate().map(slot).collect(),
            texts,
            compile_times: Vec::new(),
            code_bytes: 0,
        }
    }
}

/// How many libraries' code is in memory in this process.
#[cfg(not(target_arch = "wasm32"))]
pub fn live() -> usize {
    native::LIVE.load(std::sync::atomic::Ordering::Relaxed)
}

impl Library {
    /// Whether the code of the function at place `k` is there.
    pub fn has(&self, k: usize) -> bool {
        self.slots.get(k).is_some_and(|s| s.func != 0)
    }

    fn entry(&self, id: u32, system: bool) -> Option<(&Entry, EntryFn)> {
        let slot = self.slots.get(id.checked_sub(self.ids)? as usize)?;
        (slot.entry.system == system).then_some((&slot.entry, slot.enter?))
    }

    /// Runs `f`, entry `e`, in `cx`: the status the call ends with.
    fn enter(&self, cx: &mut Cx, e: &Entry, f: EntryFn, args: *const u8, out: *mut u8) -> i32 {
        let captures = match e.captures {
            0 => Some(std::ptr::null()),
            n => cx.captures(e.site, n as usize),
        };
        if let Some(captures) = captures {
            // Words, so every record in the frame is aligned.
            let mut frame = vec![0u64; e.frame.div_ceil(8) as usize];
            // SAFETY: the code was generated for this call record, a frame of `e.frame`
            // bytes, a capture record of `e.captures` bytes, `e.args` bytes of arguments and
            // `e.out` bytes of result, which the callers of `enter` give it.
            unsafe { f(cx, frame.as_mut_ptr().cast(), captures, args, out) };
        }
        cx.finish()
    }

    /// Runs compiled system `system` over one chunk in call `run` of the host whose table
    /// is `host`, as a module library's `luna_module_run_chunk` does: 0 or a negative status.
    ///
    /// # Safety
    /// `run` is the handle of a call in progress; `entities` points at `len` entity ids and
    /// `columns` at the columns of the system's query terms, of `len` rows each.
    pub unsafe fn run_chunk(
        &self,
        host: &'static LunaHostV2,
        system: u32,
        run: u64,
        len: usize,
        entities: *const u64,
        columns: *const *mut u8,
    ) -> i32 {
        let Some((e, f)) = self.entry(system, true) else {
            return status::NOT_FOUND;
        };
        // SAFETY: the caller's.
        let mut cx = unsafe { Cx::new(host, run, &self.texts, len as u32, entities, columns) };
        self.enter(&mut cx, e, f, std::ptr::null(), std::ptr::null_mut())
    }

    /// Runs compiled function `function` with `args` encoded by its parameters in call `run`,
    /// as a module library's `luna_module_call` does: the length of its encoded result,
    /// written to `out`, or a negative status.
    ///
    /// # Safety
    /// `run` is the handle of a call in progress.
    pub unsafe fn call(
        &self,
        host: &'static LunaHostV2,
        function: u32,
        run: u64,
        args: &[u8],
        out: &mut [u8],
    ) -> i32 {
        let Some((e, f)) = self.entry(function, false) else {
            return status::NOT_FOUND;
        };
        if args.len() < e.args as usize {
            return status::INVALID;
        }
        // SAFETY: the caller's; a function that is no system reads no chunk.
        let mut cx = unsafe {
            Cx::new(
                host,
                run,
                &self.texts,
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        // A result that does not fit is found after the function ran, as when it is encoded.
        let mut spare = Vec::new();
        let fits = out.len() >= e.out as usize;
        let to = if fits {
            out.as_mut_ptr()
        } else {
            spare.resize(e.out as usize, 0u8);
            spare.as_mut_ptr()
        };
        match self.enter(&mut cx, e, f, args.as_ptr(), to) {
            s if s < 0 => s,
            _ if !fits => status::LIMIT,
            _ => e.out as i32,
        }
    }
}
