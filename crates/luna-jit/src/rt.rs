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
    /// The arrays and maps the call made, freed when it returns.
    heap: rt::Heap,
    /// The words of the objects the call made, in blocks that never move, and how many of the
    /// last block's are taken.
    objects: Vec<Box<[std::cell::Cell<u64>]>>,
    taken: usize,
    /// The events the call read, by handle.
    events: Vec<rt::Events<Vec<u8>>>,
    /// The fault each `try` in progress caught, by the slot it opened.
    caught: Vec<Option<Fault>>,
    /// The encoded result of a call whose result has arrays, which has no fixed size.
    pub(crate) result: Vec<u8>,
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
            heap: rt::Heap::new(),
            objects: Vec::new(),
            taken: 0,
            events: Vec::new(),
            caught: Vec::new(),
            result: Vec::new(),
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
/// an `f64`, `p` a pointer; `c` the call as the first parameter of a function that can fault,
/// `x` the call as that of one that cannot; the result after `:`) and its address.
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
    get "cidipi:i", send "ciipi:", insert "cidipi:", remove "cidi:", despawn "cid:",
    attach "cidd:", detach "cid:", spawn "cipipp:d", api_call "ciiipipi:",
    call_script "ciipi:", mark "cii:", time "cip:", msg_text "ci:", msg_num "cd:",
    msg_bool "ci:", throw "cii:", throw_status "cii:",
    obj_new "xi:p",
    arr_new "xi:p", arr_put "pip:", arr_len "pi:d", arr_count "pi:i", arr_at "piip:i",
    arr_get "pidp:i", arr_set "pidp:", arr_set_grow "cipidp:", arr_push "cipip:d",
    arr_pop "pip:i", arr_slice "xpiddi:p", arr_splice "cipiddipi:p", arr_index_of "pipd:d",
    arr_includes "pipd:i", arr_fill "pipddi:", arr_length "cid:i", arr_filled "xiip:p",
    field_index "di:i",
    map_new "xi:p", map_get "pipp:i", map_has "pip:i", map_set "cipipp:", map_delete "pip:i",
    map_size "pi:d", map_start "pi:i", map_next "piipp:i", map_end "pii:",
    ev_read "ciidi:i", ev_len "xi:i", ev_next "xi:d", ev_seq "cid:d", ev_step "cid:d",
    ev_resim "cid:i", ev_record "cid:p",
    cell_get "ciii:d", cell_set "ciiid:",
    try_open "x:i", try_take "xi:i", try_rethrow "xi:", try_end "cii:",
    out_num "xd:", out_bool "xi:", out_len "xi:",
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

// ---- objects, arrays and maps of the call's heap ----
//
// A value crosses in a slot of 16 bytes: the value at 0 (an `f64`, a byte for a boolean, a
// pointer for an object, an array or a map) and, for `T | undefined`, whether it is defined as
// an `i32` at 8. An array's elements, or a map's values, are of kind 0 `f64`, 1 `bool`, 2 a
// reference, 3 to 5 the same or `undefined`; a map's kind is its keys' (0 `f64`, 1 `bool`)
// times 6 plus its values'.

/// A reference to an object, an array or a map: itself only.
#[derive(Clone, Copy)]
struct P(*const u8);

impl rt::JsValue for P {
    fn strict_eq(self, other: P) -> bool {
        std::ptr::eq(self.0, other.0)
    }

    fn same_zero(self, other: P) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

/// A value in a slot.
trait Word: Copy {
    /// The value in the slot at `p`.
    ///
    /// # Safety
    /// `p` is a slot holding a value of this kind.
    unsafe fn get(p: *const u8) -> Self;

    /// Writes the value into the slot at `p`: whether it is defined.
    ///
    /// # Safety
    /// `p` is a slot.
    unsafe fn put(self, p: *mut u8) -> i32;
}

impl Word for f64 {
    unsafe fn get(p: *const u8) -> f64 {
        unsafe { p.cast::<f64>().read_unaligned() }
    }

    unsafe fn put(self, p: *mut u8) -> i32 {
        unsafe { p.cast::<f64>().write_unaligned(self) };
        1
    }
}

impl Word for bool {
    unsafe fn get(p: *const u8) -> bool {
        unsafe { *p != 0 }
    }

    unsafe fn put(self, p: *mut u8) -> i32 {
        unsafe { *p = u8::from(self) };
        1
    }
}

impl Word for P {
    unsafe fn get(p: *const u8) -> P {
        P(unsafe { p.cast::<*const u8>().read_unaligned() })
    }

    unsafe fn put(self, p: *mut u8) -> i32 {
        unsafe { p.cast::<*const u8>().write_unaligned(self.0) };
        1
    }
}

impl<T: Word> Word for Option<T> {
    unsafe fn get(p: *const u8) -> Option<T> {
        unsafe { (p.add(8).cast::<i32>().read_unaligned() != 0).then(|| T::get(p)) }
    }

    unsafe fn put(self, p: *mut u8) -> i32 {
        let defined = match self {
            Some(v) => unsafe { v.put(p) },
            None => 0,
        };
        unsafe { p.add(8).cast::<i32>().write_unaligned(defined) };
        defined
    }
}

/// `r` written to the slot at `out`: whether it is defined (an element that is `undefined`
/// is not).
unsafe fn give<T: Word>(r: Option<T>, out: *mut u8) -> i32 {
    match r {
        Some(v) => unsafe { v.put(out) },
        None => 0,
    }
}

/// Runs `$e` with `$T` the element type of kind `$k`.
macro_rules! elem {
    ($k:expr, |$T:ident| $e:expr) => {
        match $k {
            0 => {
                type $T = f64;
                $e
            }
            1 => {
                type $T = bool;
                $e
            }
            2 => {
                type $T = P;
                $e
            }
            3 => {
                type $T = Option<f64>;
                $e
            }
            4 => {
                type $T = Option<bool>;
                $e
            }
            _ => {
                type $T = Option<P>;
                $e
            }
        }
    };
}

/// Runs `$e` with `$K` and `$V` the key and value types of map kind `$k`.
macro_rules! entry {
    ($k:expr, |$K:ident, $V:ident| $e:expr) => {
        if $k < 6 {
            type $K = f64;
            elem!($k, |$V| $e)
        } else {
            type $K = bool;
            elem!($k - 6, |$V| $e)
        }
    };
}

/// The array at `a`.
///
/// # Safety
/// `a` is an array of the call's heap whose elements are `T`s.
unsafe fn arr<'h, T>(a: *const u8) -> &'h rt::JsArray<T> {
    unsafe { &*a.cast::<rt::JsArray<T>>() }
}

/// The map at `m`.
///
/// # Safety
/// `m` is a map of the call's heap of `K` to `V`.
unsafe fn map<'h, K, V>(m: *const u8) -> &'h rt::JsMap<K, V> {
    unsafe { &*m.cast::<rt::JsMap<K, V>>() }
}

fn addr<T>(r: &T) -> *const u8 {
    (r as *const T).cast()
}

// SAFETY (every function below): generated code passes the call it was entered with, arrays
// and maps of its heap of the kinds it names, and slots in its frame.

unsafe extern "C" fn obj_new(cx: *mut Cx, words: u32) -> *const u8 {
    let cx = unsafe { &mut *cx };
    // An object without fields still has an address of its own.
    let n = words.max(1) as usize;
    let room = cx.objects.last().map_or(0, |b| b.len() - cx.taken);
    if room < n {
        // Blocks double from 64 words to 4,096, so a call that makes one object takes little.
        let size = cx
            .objects
            .last()
            .map_or(64, |b| (b.len() * 2).min(4096))
            .max(n);
        cx.objects
            .push((0..size).map(|_| std::cell::Cell::new(0)).collect());
        cx.taken = 0;
    }
    let block = cx.objects.last().expect("a block with room");
    let at = block[cx.taken..].as_ptr().cast();
    cx.taken += n;
    at
}

unsafe extern "C" fn arr_new(cx: *mut Cx, kind: u32) -> *const u8 {
    let hp = unsafe { &(*cx).heap };
    elem!(kind, |T| addr(rt::JsArray::<T>::new(hp, Vec::new())))
}

/// Adds an element of an array being built.
unsafe extern "C" fn arr_put(a: *const u8, kind: u32, v: *const u8) {
    elem!(kind, |T| unsafe {
        let _ = arr::<T>(a).push(0, T::get(v));
    })
}

unsafe extern "C" fn arr_len(a: *const u8, kind: u32) -> f64 {
    elem!(kind, |T| unsafe { arr::<T>(a).len() })
}

unsafe extern "C" fn arr_count(a: *const u8, kind: u32) -> u32 {
    elem!(kind, |T| unsafe { arr::<T>(a).len() as u32 })
}

/// Element `i`, which an iteration reads: 0 past the end, else 1 and whether it is defined.
unsafe extern "C" fn arr_at(a: *const u8, kind: u32, i: u32, out: *mut u8) -> i32 {
    elem!(kind, |T| unsafe {
        match arr::<T>(a).at(i as usize) {
            Some(v) => 1 + v.put(out),
            None => 0,
        }
    })
}

unsafe extern "C" fn arr_get(a: *const u8, kind: u32, key: f64, out: *mut u8) -> i32 {
    elem!(kind, |T| unsafe { give(arr::<T>(a).get(key), out) })
}

unsafe extern "C" fn arr_set(a: *const u8, kind: u32, key: f64, v: *const u8) {
    elem!(kind, |T| unsafe { arr::<T>(a).set(key, T::get(v)) })
}

unsafe extern "C" fn arr_set_grow(
    cx: *mut Cx,
    site: u32,
    a: *const u8,
    kind: u32,
    key: f64,
    v: *const u8,
) {
    unsafe {
        on(cx, |_| match kind {
            3 => arr::<Option<f64>>(a).set_grow(site, key, Word::get(v)),
            4 => arr::<Option<bool>>(a).set_grow(site, key, Word::get(v)),
            _ => arr::<Option<P>>(a).set_grow(site, key, Word::get(v)),
        })
    }
}

unsafe extern "C" fn arr_push(
    cx: *mut Cx,
    site: u32,
    a: *const u8,
    kind: u32,
    v: *const u8,
) -> f64 {
    unsafe { on(cx, |_| elem!(kind, |T| arr::<T>(a).push(site, T::get(v)))) }
}

unsafe extern "C" fn arr_pop(a: *const u8, kind: u32, out: *mut u8) -> i32 {
    elem!(kind, |T| unsafe { give(arr::<T>(a).pop(), out) })
}

unsafe extern "C" fn arr_slice(
    cx: *mut Cx,
    a: *const u8,
    kind: u32,
    start: f64,
    end: f64,
    has_end: i32,
) -> *const u8 {
    let hp = unsafe { &(*cx).heap };
    let end = (has_end != 0).then_some(end);
    elem!(kind, |T| addr(unsafe { arr::<T>(a) }.slice(hp, start, end)))
}

/// `a.splice(start, count, …items)`, of `n` items in slots from `items`.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn arr_splice(
    cx: *mut Cx,
    site: u32,
    a: *const u8,
    kind: u32,
    start: f64,
    count: f64,
    has_count: i32,
    items: *const u8,
    n: u32,
) -> usize {
    let count = (has_count != 0).then_some(count);
    unsafe {
        on(cx, |cx| {
            elem!(kind, |T| {
                let items: Vec<T> = (0..n as usize).map(|k| T::get(items.add(16 * k))).collect();
                let removed = arr::<T>(a).splice(&cx.heap, site, start, count, &items)?;
                Ok(addr(removed) as usize)
            })
        })
    }
}

unsafe extern "C" fn arr_index_of(a: *const u8, kind: u32, x: *const u8, from: f64) -> f64 {
    elem!(kind, |T| unsafe { arr::<T>(a).index_of(T::get(x), from) })
}

unsafe extern "C" fn arr_includes(a: *const u8, kind: u32, x: *const u8, from: f64) -> i32 {
    elem!(kind, |T| unsafe {
        i32::from(arr::<T>(a).includes(T::get(x), from))
    })
}

unsafe extern "C" fn arr_fill(
    a: *const u8,
    kind: u32,
    x: *const u8,
    start: f64,
    end: f64,
    has_end: i32,
) {
    let end = (has_end != 0).then_some(end);
    elem!(kind, |T| unsafe { arr::<T>(a).fill(T::get(x), start, end) })
}

/// The length `new Array(n)` takes.
unsafe extern "C" fn arr_length(cx: *mut Cx, site: u32, n: f64) -> u32 {
    unsafe {
        on(cx, |_| {
            rt::JsArray::<f64>::length(site, n).map(|n| n as u32)
        })
    }
}

unsafe extern "C" fn arr_filled(cx: *mut Cx, kind: u32, n: u32, x: *const u8) -> *const u8 {
    let hp = unsafe { &(*cx).heap };
    elem!(kind, |T| addr(rt::JsArray::<T>::filled(
        hp,
        n as usize,
        unsafe { T::get(x) }
    )))
}

/// The element `key` names among the `count` elements of a record's array field, or -1.
extern "C" fn field_index(key: f64, count: u32) -> i32 {
    match rt::index(key) {
        Some(i) if i < count as usize => i as i32,
        _ => -1,
    }
}

unsafe extern "C" fn map_new(cx: *mut Cx, kind: u32) -> *const u8 {
    let hp = unsafe { &(*cx).heap };
    entry!(kind, |K, V| addr(rt::JsMap::<K, V>::new(hp)))
}

unsafe extern "C" fn map_get(m: *const u8, kind: u32, k: *const u8, out: *mut u8) -> i32 {
    entry!(kind, |K, V| unsafe {
        give(map::<K, V>(m).get(K::get(k)), out)
    })
}

unsafe extern "C" fn map_has(m: *const u8, kind: u32, k: *const u8) -> i32 {
    entry!(kind, |K, V| unsafe {
        i32::from(map::<K, V>(m).has(K::get(k)))
    })
}

unsafe extern "C" fn map_set(
    cx: *mut Cx,
    site: u32,
    m: *const u8,
    kind: u32,
    k: *const u8,
    v: *const u8,
) {
    unsafe {
        on(cx, |_| {
            entry!(kind, |K, V| map::<K, V>(m).set(site, K::get(k), V::get(v)))
        })
    }
}

unsafe extern "C" fn map_delete(m: *const u8, kind: u32, k: *const u8) -> i32 {
    entry!(kind, |K, V| unsafe {
        i32::from(map::<K, V>(m).delete(K::get(k)))
    })
}

unsafe extern "C" fn map_size(m: *const u8, kind: u32) -> f64 {
    entry!(kind, |K, V| unsafe { map::<K, V>(m).size() })
}

unsafe extern "C" fn map_start(m: *const u8, kind: u32) -> u32 {
    entry!(kind, |K, V| unsafe { map::<K, V>(m).start() as u32 })
}

/// The next entry of iteration `walk`: 0 at the end, else 1 and whether its value is defined.
unsafe extern "C" fn map_next(m: *const u8, kind: u32, walk: u32, k: *mut u8, v: *mut u8) -> i32 {
    entry!(kind, |K, V| unsafe {
        match map::<K, V>(m).next_at(walk as usize) {
            Some((key, value)) => {
                key.put(k);
                1 + value.put(v)
            }
            None => 0,
        }
    })
}

unsafe extern "C" fn map_end(m: *const u8, kind: u32, walk: u32) {
    entry!(kind, |K, V| unsafe { map::<K, V>(m).end(walk as usize) })
}

// ---- a channel's events, module cells, `try` and results ----

/// `chunk.events(channel, cursor)` of records of `size` bytes: their handle.
unsafe extern "C" fn ev_read(cx: *mut Cx, site: u32, channel: u32, cursor: f64, size: u32) -> u32 {
    unsafe {
        on(cx, |cx| {
            let ev = cx.call.events_bytes(site, channel, cursor, size as usize)?;
            cx.events.push(ev);
            Ok(cx.events.len() as u32 - 1)
        })
    }
}

unsafe extern "C" fn ev_len(cx: *mut Cx, h: u32) -> u32 {
    unsafe { (&(*cx).events)[h as usize].len() as u32 }
}

unsafe extern "C" fn ev_next(cx: *mut Cx, h: u32) -> f64 {
    unsafe { (&(*cx).events)[h as usize].next() }
}

unsafe extern "C" fn ev_seq(cx: *mut Cx, h: u32, row: f64) -> f64 {
    unsafe { on(cx, |cx| cx.events[h as usize].seq(row as usize)) }
}

unsafe extern "C" fn ev_step(cx: *mut Cx, h: u32, row: f64) -> f64 {
    unsafe { on(cx, |cx| cx.events[h as usize].step(row as usize)) }
}

unsafe extern "C" fn ev_resim(cx: *mut Cx, h: u32, row: f64) -> i32 {
    unsafe {
        on(cx, |cx| {
            cx.events[h as usize]
                .resimulating(row as usize)
                .map(i32::from)
        })
    }
}

/// The record of event `row`: its address.
unsafe extern "C" fn ev_record(cx: *mut Cx, h: u32, row: f64) -> usize {
    unsafe {
        on(cx, |cx| {
            let r = cx.events[h as usize].record(row as usize)?;
            Ok(r.as_ptr() as usize)
        })
    }
}

unsafe extern "C" fn cell_get(cx: *mut Cx, site: u32, n: u32, k: u32) -> f64 {
    unsafe { on(cx, |cx| cx.call.cell(site, n as usize, k as usize)) }
}

unsafe extern "C" fn cell_set(cx: *mut Cx, site: u32, n: u32, k: u32, v: f64) {
    unsafe { on(cx, |cx| cx.call.set_cell(site, n as usize, k as usize, v)) }
}

/// Takes the fault the call is failing with into `try` slot `slot`, ending the failure: 1, or
/// 0 after a panic, which no `catch` takes.
unsafe extern "C" fn try_take(cx: *mut Cx, slot: u32) -> i32 {
    let cx = unsafe { &mut *cx };
    let Some(f) = cx.failure.take() else {
        return 0;
    };
    cx.caught[slot as usize] = Some(f);
    cx.fault = 0;
    1
}

/// `throw e` of the fault `try` slot `slot` caught: the call fails with it again.
unsafe extern "C" fn try_rethrow(cx: *mut Cx, slot: u32) {
    let cx = unsafe { &mut *cx };
    let f = cx.caught[slot as usize].clone();
    cx.fault = 1;
    cx.failure = f;
}

/// Opens the slot of a `try` that begins: each activation's `try` has its own.
unsafe extern "C" fn try_open(cx: *mut Cx) -> u32 {
    let cx = unsafe { &mut *cx };
    cx.caught.push(None);
    cx.caught.len() as u32 - 1
}

/// Closes `try` slot `slot` after its `finally`, with the slots a `finally` left by a jump
/// did not close; when the `try` left with a fault (`pending` 2) the call fails with it again.
unsafe extern "C" fn try_end(cx: *mut Cx, slot: u32, pending: u32) {
    let cx = unsafe { &mut *cx };
    let f = cx.caught[slot as usize].take();
    cx.caught.truncate(slot as usize);
    if pending == 2 {
        cx.fault = 1;
        cx.failure = f;
    }
}

unsafe extern "C" fn out_num(cx: *mut Cx, x: f64) {
    unsafe { (*cx).result.extend(x.to_le_bytes()) }
}

unsafe extern "C" fn out_bool(cx: *mut Cx, b: i32) {
    unsafe { (*cx).result.push(u8::from(b != 0)) }
}

unsafe extern "C" fn out_len(cx: *mut Cx, n: u32) {
    unsafe { (*cx).result.extend(n.to_le_bytes()) }
}
