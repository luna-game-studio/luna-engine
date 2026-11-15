//! What generated code runs in and calls: the call's record, whose first fields it reads, and
//! the runtime functions, which are the Rust functions the emitted Rust calls (`luna-script-rt`
//! and its `libm`, the host through the host table), so both forms compute the same bits and
//! fail with the same faults.

use std::panic::{AssertUnwindSafe, catch_unwind};

use luna_abi::{LunaHostV2, status};
use luna_script_rt::{self as rt, Fault, Throw, libm};

/// One call into generated code. Generated code reads `fault`, `len`, `entities` and `columns`
/// at the offsets [`Cx::LEN`], [`Cx::ENTITIES`] and [`Cx::columns`] give; the rest is the
/// runtime functions'.
#[repr(C)]
pub struct Cx<'a> {
    /// Not 0 once the call faulted: generated code returns as soon as it reads so.
    fault: i32,
    /// A system's rows, their entities and its query terms' columns.
    len: u32,
    entities: *const u64,
    columns: *const *mut u8,
    call: rt::Call,
    /// Why the call faulted; none after a panic in a runtime function.
    failure: Option<Fault>,
    /// The message of the throw in progress.
    message: String,
    texts: &'a [String],
}

impl<'a> Cx<'a> {
    pub const LEN: u32 = 4;
    pub const ENTITIES: u32 = 8;

    /// The offset of `columns` where a pointer has `pointer` bytes.
    pub const fn columns(pointer: u32) -> u32 {
        8 + pointer
    }

    /// The call `run` of the host whose table is `host`, over a chunk when it has rows.
    ///
    /// # Safety
    /// `host` outlives the call, `run` is the handle of a call in progress, and `entities` and
    /// `columns` point at `len` rows as a chunk system takes them.
    pub(crate) unsafe fn new(
        host: *const LunaHostV2,
        run: u64,
        texts: &'a [String],
        len: u32,
        entities: *const u64,
        columns: *const *mut u8,
    ) -> Cx<'a> {
        Cx {
            fault: 0,
            len,
            entities,
            columns,
            // SAFETY: the caller's.
            call: rt::Call::new(unsafe { luna_abi::rt::host(host, run) }),
            failure: None,
            message: String::new(),
            texts,
        }
    }

    pub(crate) fn fail(&mut self, f: Fault) {
        self.fault = 1;
        self.failure = Some(f);
    }

    /// The capture record of the callback this call runs, of at least `len` bytes.
    pub(crate) fn captures(&mut self, site: u32, len: usize) -> Option<*const u8> {
        match self.call.host().closure() {
            Ok(bytes) if bytes.len() >= len => Some(bytes.as_ptr()),
            Ok(_) => {
                self.fail(Fault::host(site, status::INVALID));
                None
            }
            Err(s) => {
                self.fail(Fault::host(site, s));
                None
            }
        }
    }

    /// The status the call ends with, telling the host why first when it failed: 0, the
    /// fault's status, or `PANIC` when a runtime function panicked.
    pub(crate) fn finish(&mut self) -> i32 {
        match self.failure.take() {
            None if self.fault == 0 => status::OK,
            None => status::PANIC,
            Some(f) => {
                self.call.host().fail(f.status, f.site, &f.message);
                // A thrown status that is no error still ends the call as a failure.
                if f.status < 0 {
                    f.status
                } else {
                    status::FAILED
                }
            }
        }
    }
}

const _: () = {
    assert!(std::mem::offset_of!(Cx, len) == Cx::LEN as usize);
    assert!(std::mem::offset_of!(Cx, entities) == Cx::ENTITIES as usize);
    assert!(std::mem::offset_of!(Cx, columns) == Cx::columns(size_of::<usize>() as u32) as usize);
};

/// A runtime function: its name, its signature (`i` an `i32`, `l` an `i64`, `f` an `f32`, `d`
/// an `f64`, `p` a pointer; the result after `:`) and its address.
pub struct Rt {
    pub name: &'static str,
    pub sig: &'static str,
    pub addr: fn() -> usize,
}

macro_rules! table {
    ($($f:ident $sig:literal,)*) => {
        /// The runtime functions generated code calls.
        pub static RT: &[Rt] = &[$(Rt { name: stringify!($f), sig: $sig, addr: || $f as *const () as usize },)*];
    };
}

table! {
    to_int32 "d:i", entity "d:l", rem "dd:d", rem_f32 "ff:f", js_round "d:d", sign "d:d",
    is_integer "d:i", min "dd:d", max "dd:d", pow "dd:d", hypot "dd:d", atan2 "dd:d",
    sin "d:d", cos "d:d", tan "d:d", asin "d:d", acos "d:d", atan "d:d", exp "d:d",
    expm1 "d:d", log "d:d", log1p "d:d", log2 "d:d", log10 "d:d", cbrt "d:d", sinh "d:d",
    cosh "d:d", tanh "d:d", asinh "d:d", acosh "d:d", atanh "d:d",
    get "pidipi:i", send "piipi:", insert "pidipi:", remove "pidi:", despawn "pid:",
    attach "pidd:", detach "pid:", spawn "pipipp:d", api_call "piiipipi:",
    call_script "piipi:", mark "pii:", time "pip:", msg_text "pi:", msg_num "pd:",
    msg_bool "pi:", throw "pii:", throw_status "pii:",
}

/// The index of runtime function `name` in [`RT`].
pub fn index(name: &str) -> Option<usize> {
    RT.iter().position(|f| f.name == name)
}

// ---- numbers: the functions the emitted Rust calls ----

extern "C" fn to_int32(x: f64) -> i32 {
    rt::to_int32(x)
}

extern "C" fn entity(x: f64) -> u64 {
    rt::Entity::from_number(x).0
}

extern "C" fn rem(a: f64, b: f64) -> f64 {
    a % b
}

extern "C" fn rem_f32(a: f32, b: f32) -> f32 {
    a % b
}

extern "C" fn js_round(x: f64) -> f64 {
    rt::js_round(x)
}

extern "C" fn sign(x: f64) -> f64 {
    rt::sign(x)
}

extern "C" fn is_integer(x: f64) -> i32 {
    i32::from(rt::is_integer(x))
}

extern "C" fn min(a: f64, b: f64) -> f64 {
    rt::min(a, b)
}

extern "C" fn max(a: f64, b: f64) -> f64 {
    rt::max(a, b)
}

extern "C" fn pow(x: f64, y: f64) -> f64 {
    rt::pow(x, y)
}

extern "C" fn hypot(x: f64, y: f64) -> f64 {
    rt::hypot(x, y)
}

extern "C" fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}

macro_rules! libm {
    ($($f:ident)*) => {$(
        extern "C" fn $f(x: f64) -> f64 {
            libm::$f(x)
        }
    )*};
}

libm!(sin cos tan asin acos atan exp expm1 log log1p log2 log10 cbrt sinh cosh tanh asinh acosh atanh);

// ---- the host and faults ----

/// Runs `f` on the call `cx` points at; a fault is kept for the call's end and gives `T`'s
/// default, and so does a panic, which ends the call with `PANIC`.
///
/// # Safety
/// `cx` is the call generated code was entered with.
unsafe fn on<T: Default>(cx: *mut Cx, f: impl FnOnce(&mut Cx) -> Result<T, Fault>) -> T {
    // SAFETY: generated code passes the call it was entered with, which nothing else uses
    // while a runtime function runs.
    let cx = unsafe { &mut *cx };
    match catch_unwind(AssertUnwindSafe(|| f(cx))) {
        Ok(Ok(v)) => v,
        Ok(Err(fault)) => {
            cx.fail(fault);
            T::default()
        }
        Err(_) => {
            cx.fault = 1;
            T::default()
        }
    }
}

/// `len` bytes at `p`, which generated code laid out in its frame or was given.
///
/// # Safety
/// `p` points at `len` readable bytes that live as long as the call.
unsafe fn bytes<'b>(p: *const u8, len: u32) -> &'b [u8] {
    if len == 0 {
        &[]
    } else {
        // SAFETY: the caller's.
        unsafe { std::slice::from_raw_parts(p, len as usize) }
    }
}

// SAFETY (every function below): generated code passes the call it was entered with and
// pointers into its frame or its arguments with the lengths of the layouts it was lowered
// from.

unsafe extern "C" fn get(
    cx: *mut Cx,
    site: u32,
    entity: f64,
    component: u32,
    dst: *mut u8,
    len: u32,
) -> i32 {
    unsafe {
        let dst = std::slice::from_raw_parts_mut(dst, len as usize);
        on(cx, |cx| {
            let found = cx.call.read_bytes(site, entity, component, dst)?;
            Ok(i32::from(found))
        })
    }
}

unsafe extern "C" fn send(cx: *mut Cx, site: u32, channel: u32, record: *const u8, len: u32) {
    unsafe { on(cx, |cx| cx.call.send(site, channel, bytes(record, len))) }
}

unsafe extern "C" fn insert(
    cx: *mut Cx,
    site: u32,
    entity: f64,
    component: u32,
    record: *const u8,
    len: u32,
) {
    unsafe {
        on(cx, |cx| {
            cx.call.insert(site, entity, component, bytes(record, len))
        })
    }
}

unsafe extern "C" fn remove(cx: *mut Cx, site: u32, entity: f64, component: u32) {
    unsafe { on(cx, |cx| cx.call.remove(site, entity, component)) }
}

unsafe extern "C" fn despawn(cx: *mut Cx, site: u32, entity: f64) {
    unsafe { on(cx, |cx| cx.call.despawn(site, entity)) }
}

unsafe extern "C" fn attach(cx: *mut Cx, site: u32, child: f64, parent: f64) {
    unsafe { on(cx, |cx| cx.call.attach(site, child, parent)) }
}

unsafe extern "C" fn detach(cx: *mut Cx, site: u32, entity: f64) {
    unsafe { on(cx, |cx| cx.call.detach(site, entity)) }
}

/// `commands.spawn` of `count` parts: their component ids at `ids`, their records' sizes at
/// `sizes` and the records back to back at `data`.
unsafe extern "C" fn spawn(
    cx: *mut Cx,
    site: u32,
    ids: *const u32,
    count: u32,
    sizes: *const u32,
    data: *const u8,
) -> f64 {
    unsafe {
        let mut parts = Vec::with_capacity(count as usize);
        let mut at = data;
        for k in 0..count as usize {
            let size = sizes.add(k).read_unaligned();
            parts.push((ids.add(k).read_unaligned(), bytes(at, size)));
            at = at.add(size as usize);
        }
        on(cx, |cx| cx.call.spawn(site, &parts))
    }
}

unsafe extern "C" fn api_call(
    cx: *mut Cx,
    site: u32,
    api: u32,
    entry: u32,
    input: *const u8,
    input_len: u32,
    output: *mut u8,
    output_len: u32,
) {
    unsafe {
        let output = std::slice::from_raw_parts_mut(output, output_len as usize);
        on(cx, |cx| {
            let input = bytes(input, input_len);
            cx.call.api_call_bytes(site, api, entry, input, output)
        })
    }
}

unsafe extern "C" fn call_script(cx: *mut Cx, site: u32, function: u32, args: *const u8, len: u32) {
    unsafe {
        on(cx, |cx| {
            cx.call.call_script(site, function, bytes(args, len))
        })
    }
}

unsafe extern "C" fn mark(cx: *mut Cx, site: u32, row: u32) {
    unsafe {
        on(cx, |cx| {
            let marked = cx.call.host().mark_changed(row as usize);
            marked.map_err(|s| Fault::host(site, s))
        })
    }
}

/// Writes `chunk.dt` and `chunk.step` to `out`.
unsafe extern "C" fn time(cx: *mut Cx, site: u32, out: *mut f64) {
    unsafe {
        on(cx, |cx| {
            let t = cx.call.host().chunk_time();
            let (dt, step) = t.map_err(|s| Fault::host(site, s))?;
            out.write_unaligned(dt);
            out.add(1).write_unaligned(step as f64);
            Ok(())
        })
    }
}

unsafe extern "C" fn msg_text(cx: *mut Cx, text: u32) {
    unsafe {
        on(cx, |cx| {
            cx.message.push_str(&cx.texts[text as usize]);
            Ok(())
        })
    }
}

unsafe extern "C" fn msg_num(cx: *mut Cx, x: f64) {
    unsafe {
        on(cx, |cx| {
            cx.message.push_str(&rt::num_to_string(x));
            Ok(())
        })
    }
}

unsafe extern "C" fn msg_bool(cx: *mut Cx, b: i32) {
    unsafe {
        on(cx, |cx| {
            cx.message.push_str(if b != 0 { "true" } else { "false" });
            Ok(())
        })
    }
}

/// `throw new <kind>(message)`: 0 `Error`, 1 `RangeError`, 2 `TypeError`.
unsafe extern "C" fn throw(cx: *mut Cx, site: u32, kind: u32) {
    unsafe {
        on(cx, |cx| {
            let kind = [Throw::Error, Throw::RangeError, Throw::TypeError][kind as usize];
            Err::<(), _>(Fault::throw(site, kind, &std::mem::take(&mut cx.message)))
        })
    }
}

/// `throw new Status(code, message)`.
unsafe extern "C" fn throw_status(cx: *mut Cx, site: u32, code: i32) {
    unsafe {
        on(cx, |cx| {
            let message = std::mem::take(&mut cx.message);
            Err::<(), _>(Fault::status(site, code, message))
        })
    }
}
