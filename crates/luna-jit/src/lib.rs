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

/// A module's typed functions as generated code in memory: the typed tier's module library.
pub struct Library {
    /// The first function's id; the others follow in the description's order.
    ids: u32,
    /// Per typed function, how the host enters it; none for a helper that takes or returns a
    /// record.
    entries: Vec<(Entry, Option<EntryFn>)>,
    texts: Vec<String>,
    /// How long each typed function took to compile, and the bytes of all the code.
    pub compile_times: Vec<Duration>,
    pub code_bytes: usize,
    /// The code's memory, freed when the library drops.
    #[cfg(not(target_arch = "wasm32"))]
    _code: native::Code,
}

/// Lowers every function of `typed` (its description's ids start at `ids`) to machine code.
#[cfg(not(target_arch = "wasm32"))]
pub fn compile(typed: &luna_tsc::Typed, ids: u32) -> Result<Library, String> {
    assemble(lower::lower(typed, ids, flat::T::I64)?, ids)
}

/// Turns functions lowered with 64-bit pointers into machine code; their ids start at `ids`.
/// This is the part of [`compile`] that takes time, and it needs nothing but `lowered`, so it
/// can run on another thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn assemble(lowered: flat::Lowered, ids: u32) -> Result<Library, String> {
    let code = native::compile(&lowered)?;
    // A function's time is its own and its entry wrapper's.
    let time = |(k, e): (usize, &Entry)| match e.func {
        Some(w) if w != k => code.times[k] + code.times[w],
        _ => code.times[k],
    };
    let compile_times = lowered.entries.iter().enumerate().map(time).collect();
    let entries = lowered.entries.into_iter().map(|e| {
        // SAFETY: an entry's function was generated with the entry signature.
        let f = e
            .func
            .map(|k| unsafe { std::mem::transmute::<*const u8, EntryFn>(code.functions[k]) });
        (e, f)
    });
    Ok(Library {
        ids,
        entries: entries.collect(),
        texts: lowered.texts,
        compile_times,
        code_bytes: code.bytes,
        _code: code,
    })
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
        let enter = |entry: Entry| {
            // SAFETY: a function pointer is a table index here, and the caller's: the slot
            // holds the entry's function, which was generated with the entry signature.
            let f = entry
                .func
                .map(|w| unsafe { std::mem::transmute::<usize, EntryFn>(base as usize + w) });
            (entry, f)
        };
        Library {
            ids,
            entries: entries.into_iter().map(enter).collect(),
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
    fn entry(&self, id: u32, system: bool) -> Option<(&Entry, EntryFn)> {
        let (e, f) = self.entries.get(id.checked_sub(self.ids)? as usize)?;
        (e.system == system).then_some((e, (*f)?))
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
        // The result the last call kept, which did not fit its buffer.
        if function == luna_script_rt::Writer::PENDING {
            return luna_script_rt::Writer::pending(out).map_or_else(|s| s, |n| n as i32);
        }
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
        if e.dynamic {
            let s = self.enter(&mut cx, e, f, args.as_ptr(), std::ptr::null_mut());
            if s < 0 {
                return s;
            }
            // A result longer than `out` is kept for the host to take with one that fits.
            let mut w = luna_script_rt::Writer::new(out);
            let _ = w.bytes(&cx.result);
            return w.finish() as i32;
        }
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
