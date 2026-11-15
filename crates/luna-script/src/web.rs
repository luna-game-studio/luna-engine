//! The browser backend (the web build), for trusted script modules: the page's own JS engine,
//! in a script realm per script module load (`runtime/realm.js`: a hidden same-origin iframe
//! with its globals pruned).
//!
//! The module's files run as functions (`esm.rs`): a browser loads ES modules only
//! asynchronously, and a load runs inside `App::add_module`. Chunk columns are views on the
//! engine module's memory, in place, made again when a host call grows it. The engine calls into
//! the realm through `realm.js`'s functions, with numbers only for chunk calls and API entries;
//! the runtime's raw functions call [`luna_script_raw`], an export of the engine module, with
//! text, bytes and ids copied into memory [`luna_script_alloc`] hands out. JavaScript in a
//! browser cannot wait for a promise within a call, so a callback that returns one faults.

#![allow(clippy::too_many_arguments)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use luna_abi::status;
use serde_json::{Value as Json, json};
use wasm_bindgen::prelude::*;

use crate::backend::{CONTRACT, ChunkCall, Engine, Feed, RUNTIME, prelude, thrown};
use crate::esm::{FunctionModule, function_module};
use crate::raw::{Arg, Fail, Kind, RAW, Ret, Shared};
use crate::source::{CONTRACT_RUNTIME, Program};
use crate::transform::remap_with;

#[wasm_bindgen(module = "/src/runtime/realm.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    fn luna_realm_new(
        name: &str,
        shared: u32,
        exports: JsValue,
        memory: JsValue,
        table: &str,
        statuses: &str,
        prelude: &str,
    ) -> Result<u32, JsValue>;
    fn luna_realm_define(realm: u32, name: &str, code: &str);
    fn luna_realm_call(realm: u32, what: &str, index: u32, text: &str) -> i32;
    fn luna_realm_take(realm: u32) -> String;
    fn luna_realm_run(
        realm: u32,
        system: u32,
        rows: u32,
        entities: u32,
        columns: u32,
        count: u32,
        marks: u32,
        dt: f64,
        step: f64,
        nans: bool,
    ) -> i32;
    fn luna_realm_serve(
        realm: u32,
        table: u32,
        entry: u32,
        input: u32,
        input_len: u32,
        output: u32,
        output_len: u32,
        exclusive: u32,
    ) -> i32;
    fn luna_realm_drop(realm: u32);
}

/// The page's side of the typed tier (`runtime/tier.js`).
#[cfg(feature = "jit")]
#[wasm_bindgen(module = "/src/runtime/tier.js")]
extern "C" {
    fn luna_tier_compile(
        bytes: &[u8],
        count: u32,
        rt: &str,
        table: JsValue,
        memory: JsValue,
    ) -> u32;
    fn luna_tier_state(ticket: u32) -> i32;
    fn luna_tier_error(ticket: u32) -> String;
    fn luna_tier_ms(ticket: u32) -> f64;
    fn luna_tier_drop(ticket: u32);
}

/// Whether the page refuses WebAssembly, as a content security policy without
/// `'wasm-unsafe-eval'` does: the tier stays off for the page from then on.
#[cfg(feature = "jit")]
static TIER_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "jit")]
pub(crate) fn tier_refused() -> bool {
    TIER_REFUSED.load(std::sync::atomic::Ordering::Relaxed)
}

/// A load's typed functions as a WebAssembly module the browser compiles: once it has, they
/// are in the engine module's function table, until this is dropped.
#[cfg(feature = "jit")]
pub(crate) struct TierCompile {
    ticket: u32,
    entries: Vec<luna_jit::flat::Entry>,
    texts: Vec<String>,
}

#[cfg(feature = "jit")]
impl TierCompile {
    /// Hands the page the WebAssembly of `lowered`, with where the engine module's table
    /// holds each runtime function it imports.
    pub(crate) fn start(lowered: luna_jit::flat::Lowered) -> TierCompile {
        let bytes = luna_jit::wasm::module(&lowered, cfg!(target_feature = "atomics"));
        let rt: serde_json::Map<String, Json> = (luna_jit::wasm::imports(&lowered).iter())
            .map(|&k| {
                let f = &luna_jit::rt::RT[k];
                // A function's address is its index in the table.
                (f.name.to_string(), json!((f.addr)()))
            })
            .collect();
        let ticket = luna_tier_compile(
            &bytes,
            lowered.funcs.len() as u32,
            &Json::Object(rt).to_string(),
            wasm_bindgen::function_table(),
            wasm_bindgen::memory(),
        );
        TierCompile {
            ticket,
            entries: lowered.entries,
            texts: lowered.texts,
        }
    }

    /// What the compile ended with, once it has: the browser never blocks for one.
    pub(crate) fn done(&self, _wait: bool) -> Option<crate::tier::Compiled> {
        match luna_tier_state(self.ticket) {
            -1 => None,
            base if base >= 0 => {
                let (entries, texts) = (self.entries.clone(), self.texts.clone());
                // SAFETY: the page put the module's function `k` at `base + k` in the table,
                // where it stays until this is dropped, after the library made here.
                let mut code = unsafe {
                    luna_jit::Library::installed(
                        entries,
                        texts,
                        crate::library::TIER_IDS,
                        base as u32,
                    )
                };
                let took = luna_tier_ms(self.ticket) / 1e3;
                code.compile_times
                    .push(std::time::Duration::from_secs_f64(took));
                Some(Ok(code))
            }
            -2 => Some(Err(format!(
                "the page refused this module's WebAssembly: {}",
                luna_tier_error(self.ticket)
            ))),
            _ => {
                TIER_REFUSED.store(true, std::sync::atomic::Ordering::Relaxed);
                Some(Err(format!(
                    "the page refused its WebAssembly, so the typed tier is off for this page \
                     (a content security policy must allow 'wasm-unsafe-eval'): {}",
                    luna_tier_error(self.ticket)
                )))
            }
        }
    }
}

#[cfg(feature = "jit")]
impl Drop for TierCompile {
    fn drop(&mut self) {
        luna_tier_drop(self.ticket);
    }
}

const PENDING: &str = "a promise was still pending when the call returned: in the browser a \
                       call cannot wait for one, so script callbacks there return values";

/// A script module's realm.
pub(crate) struct Browser {
    realm: u32,
    program: Arc<Program>,
    /// What the realm's raw functions act on.
    _shared: Arc<Shared>,
    /// The function forms defined in the realm, by module name, for positions in exceptions.
    modules: Mutex<HashMap<String, FunctionModule>>,
    /// A chunk call's columns as (pointer, length) pairs.
    columns: Mutex<Vec<u32>>,
}

/// The code of module `name`: the runtime, the contract runtime, or the program's.
fn code<'p>(program: &'p Program, name: &str) -> Option<&'p str> {
    match name {
        "luna" => Some(RUNTIME),
        CONTRACT_RUNTIME => Some(CONTRACT),
        name => program.code(name),
    }
}

impl Browser {
    /// A fresh realm with the globals pruned, the raw functions bound and the `luna` runtime
    /// evaluated.
    pub(crate) fn new(program: Arc<Program>, shared: Arc<Shared>) -> Result<Browser, String> {
        let table: Vec<(&str, String)> = RAW
            .iter()
            .map(|f| {
                let kinds = f.args.iter().map(|k| match k {
                    Kind::Num => 'n',
                    Kind::Text => 't',
                    Kind::Bytes => 'b',
                    Kind::Ids => 'i',
                });
                (f.name, kinds.collect())
            })
            .collect();
        let statuses: serde_json::Map<String, Json> = status::ALL
            .iter()
            .map(|(code, name)| (name.to_string(), json!(code)))
            .collect();
        let realm = luna_realm_new(
            &shared.module,
            Arc::as_ptr(&shared) as usize as u32,
            wasm_bindgen::exports(),
            wasm_bindgen::memory(),
            &json!(table).to_string(),
            &Json::Object(statuses).to_string(),
            &prelude(program.platform),
        )
        .map_err(|e| format!("cannot make the script realm: {e:?}"))?;
        let b = Browser {
            realm,
            program,
            _shared: shared,
            modules: Mutex::new(HashMap::new()),
            columns: Mutex::new(Vec::new()),
        };
        let started = b.define("luna").and_then(|()| b.define(CONTRACT_RUNTIME));
        let started = started.and_then(|()| b.call("start", 0, CONTRACT_RUNTIME));
        started.map_err(|(_, why)| why)?;
        Ok(b)
    }

    /// Defines module `name` and every module it imports in the realm, once each.
    fn define(&self, name: &str) -> Result<(), Fail> {
        let mut modules = self.modules.lock().unwrap();
        let mut queue = vec![name.to_string()];
        while let Some(name) = queue.pop() {
            if modules.contains_key(&name) {
                continue;
            }
            let failed = |why: String| (status::FAILED, why);
            let js = code(&self.program, &name).ok_or_else(|| failed(format!("no `{name}`")))?;
            let link = |spec: &str| self.program.link(&name, spec).map(str::to_string);
            let m = function_module(&name, js, link).map_err(failed)?;
            luna_realm_define(self.realm, &name, &m.code);
            queue.extend(m.imports.iter().cloned());
            modules.insert(name, m);
        }
        Ok(())
    }

    /// The exception the last call left, with positions in the realm's function forms mapped
    /// back to the modules' code.
    fn error(&self) -> Fail {
        let text = luna_realm_take(self.realm);
        let e: Json = serde_json::from_str(&text).unwrap_or_default();
        if e["pending"] == true {
            return (status::PANIC, PENDING.into());
        }
        if let Some(t) = e["threw"].as_str() {
            return (status::PANIC, format!("threw {t}"));
        }
        let s = |k: &str| e[k].as_str().unwrap_or_default().to_string();
        let code = e["status"].as_i64().map(|c| c as i32);
        let (code, mut why) = thrown(&s("name"), &s("message"), &s("stack"), code);
        for (name, m) in self.modules.lock().unwrap().iter() {
            why = remap_with(&why, name, |line, col| m.position(line, col));
        }
        (code, why)
    }

    fn call(&self, what: &str, index: u32, text: &str) -> Result<(), Fail> {
        match luna_realm_call(self.realm, what, index, text) {
            0 => Ok(()),
            _ => Err(self.error()),
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        luna_realm_drop(self.realm);
    }
}

impl Engine for Browser {
    fn evaluate(&self, entry: &str) -> Result<(), Fail> {
        self.define(entry)?;
        self.call("evaluate", 0, entry)
    }

    fn load(&self) -> Result<(), Fail> {
        self.call("load", 0, "")
    }

    fn unload(&self) -> Result<(), Fail> {
        self.call("unload", 0, "")
    }

    fn run_chunks(&self, system: u32, dt: f64, step: f64, feed: &mut Feed) -> Result<(), Fail> {
        let mut columns = self.columns.lock().unwrap();
        feed(&mut |c: &ChunkCall| {
            columns.clear();
            for &(p, len, _) in c.columns {
                columns.extend([p as usize as u32, len as u32]);
            }
            let marks = c.marks.map_or(0, |m| m as usize as u32);
            let r = luna_realm_run(
                self.realm,
                system,
                c.rows as u32,
                c.entities as usize as u32,
                columns.as_ptr() as usize as u32,
                c.columns.len() as u32,
                marks,
                dt,
                step,
                c.nans,
            );
            if r == 0 { Ok(()) } else { Err(self.error()) }
        })
    }

    fn invoke(&self, index: u32, args: &str) -> Result<String, Fail> {
        self.call("invoke", index, args)?;
        Ok(luna_realm_take(self.realm))
    }

    fn call_script(&self, function: u32, args: &[u8]) -> Result<Vec<u8>, Fail> {
        let hex: String = args.iter().map(|b| format!("{b:02x}")).collect();
        self.call("call_script", function, &hex)?;
        let out: String = serde_json::from_str(&luna_realm_take(self.realm)).unwrap_or_default();
        let byte = |k: usize| u8::from_str_radix(out.get(2 * k..2 * k + 2)?, 16).ok();
        Ok((0..out.len() / 2).filter_map(byte).collect())
    }

    fn serve(
        &self,
        index: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
        exclusive: bool,
    ) -> Result<(), Fail> {
        let r = luna_realm_serve(
            self.realm,
            index,
            entry,
            input.as_ptr() as usize as u32,
            input.len() as u32,
            output.as_mut_ptr() as usize as u32,
            output.len() as u32,
            u32::from(exclusive),
        );
        if r == 0 { Ok(()) } else { Err(self.error()) }
    }
}

/// A raw call's result that is not a number, kept until the realm reads it: its kind (0
/// undefined, 1 text, 2 bytes, 3 events), numbers and byte parts.
#[derive(Default)]
struct Kept {
    kind: u32,
    nums: [f64; 2],
    parts: Vec<Vec<u8>>,
}

thread_local! {
    static KEPT: RefCell<Kept> = RefCell::new(Kept::default());
}

/// Memory for a raw call's text, bytes or ids argument: `len` bytes, 8-aligned (an API call's
/// records are read in place). The realm frees it with [`luna_script_free`].
#[wasm_bindgen]
pub fn luna_script_alloc(len: u32) -> u32 {
    let words = vec![0u64; (len as usize).div_ceil(8)].into_boxed_slice();
    Box::into_raw(words) as *mut u64 as usize as u32
}

#[wasm_bindgen]
pub fn luna_script_free(ptr: u32, len: u32) {
    let words =
        std::ptr::slice_from_raw_parts_mut(ptr as usize as *mut u64, (len as usize).div_ceil(8));
    // SAFETY: `luna_script_alloc(len)` made it, and the realm frees it once.
    drop(unsafe { Box::from_raw(words) });
}

/// Raw function `f` of `raw::RAW` for the realm of `shared`. A number argument `k` is `a<k>`;
/// any other is `n<k>` bytes at address `a<k>`. Returns the number, or NaN when the result
/// waits in [`luna_script_ret_kind`] and the functions after it.
/// `len` bytes at `at`, or none.
///
/// # Safety
/// They must be valid and unaliased while the slice lives.
unsafe fn argument<'a>(at: f64, len: u32) -> &'a mut [u8] {
    if len == 0 {
        return &mut [];
    }
    // SAFETY: as the caller promises.
    unsafe { std::slice::from_raw_parts_mut(at as usize as *mut u8, len as usize) }
}

#[wasm_bindgen]
pub fn luna_script_raw(
    shared: u32,
    f: u32,
    a0: f64,
    a1: f64,
    a2: f64,
    a3: f64,
    n0: u32,
    n1: u32,
    n2: u32,
    n3: u32,
) -> f64 {
    let Some(f) = RAW.get(f as usize) else {
        return f64::from(status::INVALID);
    };
    // SAFETY: a realm's `Browser` keeps its `Shared` alive, and removes the realm when dropped.
    let shared = unsafe { &*(shared as usize as *const Shared) };
    let (a, n) = ([a0, a1, a2, a3], [n0, n1, n2, n3]);
    // SAFETY: the realm copied `n[k]` bytes for this call to `a[k]`, from `luna_script_alloc`.
    let bytes = |k: usize| unsafe { argument(a[k], n[k]) };
    let mut args: Vec<Arg> = f
        .args
        .iter()
        .enumerate()
        .map(|(k, kind)| match kind {
            Kind::Num => Arg::Num(a[k]),
            Kind::Text => Arg::Text(String::from_utf8_lossy(bytes(k)).into_owned()),
            Kind::Bytes => Arg::Bytes(bytes(k).into()),
            Kind::Ids => {
                let (ids, _) = bytes(k).as_chunks::<4>();
                Arg::Ids(ids.iter().map(|b| u32::from_le_bytes(*b)).collect())
            }
        })
        .collect();
    let kept = match shared.raw(f.raw, &mut args) {
        Ret::Num(n) => return n,
        Ret::Undefined => Kept::default(),
        Ret::Text(s) => Kept {
            kind: 1,
            parts: vec![s.into_bytes()],
            ..Kept::default()
        },
        Ret::Bytes(b) => Kept {
            kind: 2,
            parts: vec![b],
            ..Kept::default()
        },
        Ret::Events(ev) => Kept {
            kind: 3,
            nums: [ev.next, f64::from(ev.size)],
            parts: vec![
                ev.headers.iter().flat_map(|h| h.to_le_bytes()).collect(),
                ev.records,
                ev.payloads,
                ev.offsets.iter().flat_map(|o| o.to_le_bytes()).collect(),
            ],
        },
    };
    KEPT.set(kept);
    f64::NAN
}

#[wasm_bindgen]
pub fn luna_script_ret_kind() -> u32 {
    KEPT.with_borrow(|k| k.kind)
}

#[wasm_bindgen]
pub fn luna_script_ret_num(k: u32) -> f64 {
    KEPT.with_borrow(|kept| kept.nums.get(k as usize).copied().unwrap_or(0.0))
}

#[wasm_bindgen]
pub fn luna_script_ret_ptr(k: u32) -> u32 {
    KEPT.with_borrow(|kept| {
        kept.parts
            .get(k as usize)
            .map_or(0, |p| p.as_ptr() as usize as u32)
    })
}

#[wasm_bindgen]
pub fn luna_script_ret_len(k: u32) -> u32 {
    KEPT.with_borrow(|kept| kept.parts.get(k as usize).map_or(0, |p| p.len() as u32))
}
